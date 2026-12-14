//! Sending a request and getting its answer.

use crate::report::{Report, Status};
use std::{fmt, io, thread, time::Duration};

/// How a device is reached: one feature report out, one back.
pub trait Link {
    /// Sends a sealed request.
    ///
    /// # Errors
    ///
    /// When the operating system refuses the write.
    fn send(&mut self, request: &Report) -> io::Result<()>;

    /// Reads the device's current answer.
    ///
    /// # Errors
    ///
    /// When the operating system refuses the read.
    fn receive(&mut self) -> io::Result<Report>;
}

/// Why an exchange failed.
#[derive(Debug)]
pub enum Error {
    /// The operating system refused the read or write.
    Io(io::Error),
    /// The device answered with something other than [`Status::Ok`].
    Device(Status),
    /// Only answers to *another* program's requests came back: Razer
    /// Synapse (or another app) is driving the device at the same time.
    Taken,
    /// The device kept saying "busy".
    Busy,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "{e}"),
            Self::Device(s) => write!(f, "the device answered: {s}"),
            Self::Taken => f.write_str(
                "another program is talking to the device (Razer Synapse?); \
                 quit it and try again",
            ),
            Self::Busy => f.write_str("the device stayed busy"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// How many answers to read before giving up.
const READS: u32 = 10;

/// Sends `request` (already sealed) and returns the device's answer.
///
/// Waits `wait` before each read. Answers to other programs' requests and
/// "busy" answers are read past.
///
/// # Errors
///
/// [`Error::Io`], [`Error::Device`] for a refusal, [`Error::Taken`] when
/// only foreign answers came back, [`Error::Busy`].
pub fn exchange(link: &mut dyn Link, request: &Report, wait: Duration) -> Result<Report, Error> {
    link.send(request)?;
    let mut foreign = false;
    for _ in 0..READS {
        thread::sleep(wait);
        let answer = link.receive()?;
        if !answer.answers(request) {
            foreign = true;
            continue;
        }
        match answer.status() {
            Status::Ok => return Ok(answer),
            Status::Busy | Status::New => {}
            other => return Err(Error::Device(other)),
        }
    }
    Err(if foreign { Error::Taken } else { Error::Busy })
}

/// A link that prints each request and answers with an echo.
///
/// Answers carry the request's bytes with status "ok", so readers return
/// the values that were sent (or zeros for a pure read).
#[derive(Default)]
pub struct DryRun {
    last: Option<Report>,
}

impl Link for DryRun {
    fn send(&mut self, request: &Report) -> io::Result<()> {
        println!("would send: {request}");
        self.last = Some(*request);
        Ok(())
    }

    fn receive(&mut self) -> io::Result<Report> {
        let mut answer = self.last.unwrap_or_else(|| Report::new(0, 0, 0));
        answer.0[0] = 2;
        Ok(answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct Script(VecDeque<Report>);

    impl Link for Script {
        fn send(&mut self, _: &Report) -> io::Result<()> {
            Ok(())
        }
        fn receive(&mut self) -> io::Result<Report> {
            Ok(self
                .0
                .pop_front()
                .unwrap_or_else(|| Report::new(0x0F, 0x03, 0x47)))
        }
    }

    fn answer(class: u8, id: u8, status: u8) -> Report {
        let mut r = Report::new(class, id, 2);
        r.0[0] = status;
        r
    }

    #[test]
    fn skips_foreign_and_busy_answers() {
        let req = Report::new(0x00, 0x81, 2).sealed(0xFF);
        let mut link = Script(
            [
                answer(0x0F, 0x03, 2),
                answer(0x00, 0x81, 1),
                answer(0x00, 0x81, 2),
            ]
            .into(),
        );
        let got = exchange(&mut link, &req, Duration::ZERO).unwrap();
        assert_eq!(got.status(), Status::Ok);
    }

    #[test]
    fn only_foreign_answers_means_taken() {
        let req = Report::new(0x00, 0x81, 2).sealed(0xFF);
        let mut link = Script(VecDeque::new());
        assert!(matches!(
            exchange(&mut link, &req, Duration::ZERO),
            Err(Error::Taken)
        ));
    }

    #[test]
    fn refusal_is_reported() {
        let req = Report::new(0x00, 0x81, 2).sealed(0xFF);
        let mut link = Script([answer(0x00, 0x81, 4)].into());
        assert!(matches!(
            exchange(&mut link, &req, Duration::ZERO),
            Err(Error::Device(Status::Timeout))
        ));
    }
}
