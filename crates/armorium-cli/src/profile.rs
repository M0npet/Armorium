//! `armorium profile …` — named snapshots of the equaliser, effects and
//! microphone (shared with the app; switching for games is done by the
//! app while it runs).

use armorium_engine::profiles::{parse_games, Live, Profiles};

/// Settings name of the ROG Theta 7.1 (same as in the app).
const DEVICE: &str = "rog-theta-71";

pub const USAGE: &str = "\
  profile list                          ROG Theta 7.1: sound profiles
                                        (equaliser + effects + microphone)
  profile save <NAME>                   keep the current sound as NAME
                                        (replaces NAME if it exists)
  profile load <NAME>                   make NAME the current sound
  profile rename <NAME> <NEW>           rename a profile
  profile delete <NAME>                 delete a profile
  profile games <NAME> [EXE,...]        games that load NAME while they run
                                        in the app (none: clears them)
  profile auto on|off                   switch profiles for games";

/// Runs a `profile` command; `None` means the arguments were wrong.
pub fn run(args: &[&str]) -> Option<Result<(), String>> {
    let mut p = Profiles::load(DEVICE);
    let find = |p: &Profiles, name: &str| {
        p.index(name)
            .ok_or_else(|| format!("there is no profile \"{name}\""))
    };
    let result = match args {
        ["list"] => {
            list(&p);
            return Some(Ok(()));
        }
        ["save", name] => match p.index(name) {
            Some(i) => {
                p.list[i].take(Live::read(DEVICE));
                p.active = Some(p.list[i].name.clone());
                Ok(())
            }
            None => p
                .add(name, Live::read(DEVICE))
                .map(|_| ())
                .map_err(|e| e.to_string()),
        },
        ["load", name] => find(&p, name).and_then(|i| {
            p.list[i]
                .live()
                .write(DEVICE)
                .map_err(|e| format!("can't write the settings: {e}"))?;
            p.active = Some(p.list[i].name.clone());
            Ok(())
        }),
        ["rename", name, new] => {
            find(&p, name).and_then(|i| p.rename(i, new).map_err(|e| e.to_string()))
        }
        ["delete", name] => find(&p, name).and_then(|i| p.delete(i).map_err(|e| e.to_string())),
        ["games", name, rest @ ..] => find(&p, name).map(|i| {
            p.list[i].games = parse_games(&rest.join(","));
        }),
        ["auto", v @ ("on" | "off")] => {
            p.auto = *v == "on";
            Ok(())
        }
        _ => return None,
    };
    Some(result.and_then(|()| {
        p.save(DEVICE)
            .map_err(|e| format!("can't write the profiles: {e}"))?;
        list(&p);
        Ok(())
    }))
}

fn list(p: &Profiles) {
    if p.list.is_empty() {
        println!("no profiles yet (`armorium profile save <NAME>`)");
    }
    let live = Live::read(DEVICE);
    for (i, x) in p.list.iter().enumerate() {
        let active = p.active_index() == Some(i);
        let mark = match (active, x.live() == live) {
            (true, true) => "*",
            (true, false) => "* (changed since)",
            _ => " ",
        };
        let games = if x.games.is_empty() {
            String::new()
        } else {
            format!("  games: {}", x.games.join(", "))
        };
        println!("{mark} {}{games}", x.name);
    }
    println!("switching for games: {}", if p.auto { "on" } else { "off" });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_arguments_are_rejected() {
        assert!(run(&["load"]).is_none());
        assert!(run(&["auto", "maybe"]).is_none());
        assert!(run(&["rename", "a"]).is_none());
    }
}
