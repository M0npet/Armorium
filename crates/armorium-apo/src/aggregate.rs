//! COM aggregation for the APO.
//!
//! The Windows audio engine creates system-effect APOs as part of an
//! aggregate: `IClassFactory::CreateInstance` gets a controlling ("outer")
//! `IUnknown` and must hand back a *non-delegating* `IUnknown` of the new
//! object. A factory that refuses (`CLASS_E_NOAGGREGATION`) makes the whole
//! effect chain fail, and every stream on the output fails to open with
//! `E_NOTIMPL`.
//!
//! `windows-rs` objects can't be aggregated, so this is a small hand-written
//! COM object: the non-delegating `IUnknown` plus one vtable per APO
//! interface. `QueryInterface`, `AddRef` and `Release` on those interfaces go
//! to the outer object, as aggregation requires; every other method is
//! forwarded to an ordinary (non-aggregated) APO object it owns.

use std::ffi::c_void;
use std::mem::offset_of;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::{IUnknown, IUnknown_Vtbl, Interface, GUID, HRESULT};
use windows::Win32::Foundation::{E_NOINTERFACE, E_POINTER, HANDLE, S_OK};
use windows::Win32::Media::Audio::Apo::{
    IAudioProcessingObject, IAudioProcessingObjectConfiguration,
    IAudioProcessingObjectConfiguration_Vtbl, IAudioProcessingObjectRT,
    IAudioProcessingObjectRT_Vtbl, IAudioProcessingObject_Vtbl, IAudioSystemEffects,
    IAudioSystemEffects2, IAudioSystemEffects2_Vtbl, IAudioSystemEffects_Vtbl,
    APO_CONNECTION_DESCRIPTOR, APO_CONNECTION_PROPERTY, APO_REG_PROPERTIES,
};

/// The aggregated object. `repr(C)` so that each vtable field's address is
/// the interface pointer handed out, and the field's offset leads back to
/// the object.
#[repr(C)]
pub(crate) struct Aggregate {
    /// Non-delegating `IUnknown`; must stay the first field.
    unknown: &'static IUnknown_Vtbl,
    apo: &'static IAudioProcessingObject_Vtbl,
    rt: &'static IAudioProcessingObjectRT_Vtbl,
    cfg: &'static IAudioProcessingObjectConfiguration_Vtbl,
    /// Serves both `IAudioSystemEffects` and `IAudioSystemEffects2` (the
    /// second extends the first).
    fx: &'static IAudioSystemEffects2_Vtbl,
    refs: AtomicU32,
    /// The controlling `IUnknown`. Not reference-counted: in an aggregate
    /// the outer object owns the inner one, never the other way round.
    outer: *mut c_void,
    inner_apo: IAudioProcessingObject,
    inner_rt: IAudioProcessingObjectRT,
    inner_cfg: IAudioProcessingObjectConfiguration,
    inner_fx: IAudioSystemEffects2,
}

const OFF_APO: usize = offset_of!(Aggregate, apo);
const OFF_RT: usize = offset_of!(Aggregate, rt);
const OFF_CFG: usize = offset_of!(Aggregate, cfg);
const OFF_FX: usize = offset_of!(Aggregate, fx);

/// Wraps `inner` (an ordinary APO object) for the controlling `outer`.
/// Returns the non-delegating `IUnknown`, with one reference.
///
/// # Errors
///
/// `E_NOINTERFACE` when `inner` lacks one of the APO interfaces.
pub(crate) fn create(outer: *mut c_void, inner: &IUnknown) -> windows::core::Result<*mut c_void> {
    let object = Box::new(Aggregate {
        unknown: &UNKNOWN_VTBL,
        apo: &APO_VTBL,
        rt: &RT_VTBL,
        cfg: &CFG_VTBL,
        fx: &FX_VTBL,
        refs: AtomicU32::new(1),
        outer,
        inner_apo: inner.cast()?,
        inner_rt: inner.cast()?,
        inner_cfg: inner.cast()?,
        inner_fx: inner.cast()?,
    });
    Ok(Box::into_raw(object).cast())
}

/// The object behind an interface pointer whose vtable field is at `off`.
///
/// # Safety
/// `this` must be a pointer this module handed out for that field.
unsafe fn object<'a>(this: *mut c_void, off: usize) -> &'a Aggregate {
    // SAFETY: per the contract, `this` points `off` bytes into a live
    // Aggregate.
    unsafe { &*this.cast::<u8>().sub(off).cast::<Aggregate>() }
}

/// The outer object's vtable.
///
/// # Safety
/// `outer` must be a live COM pointer.
unsafe fn outer_vtbl(outer: *mut c_void) -> &'static IUnknown_Vtbl {
    // SAFETY: a COM pointer points at its vtable pointer.
    unsafe { &**outer.cast::<*const IUnknown_Vtbl>() }
}

// --- Non-delegating IUnknown -------------------------------------------

unsafe extern "system" fn nd_query(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    if iid.is_null() || out.is_null() {
        return E_POINTER;
    }
    // SAFETY: `this` is the object's first field, so the object itself;
    // `iid` and `out` were checked for null.
    unsafe {
        let base = this.cast::<u8>();
        let iid = &*iid;
        if *iid == IUnknown::IID {
            *out = this;
            nd_add_ref(this);
            return S_OK;
        }
        let off = if *iid == IAudioProcessingObject::IID {
            OFF_APO
        } else if *iid == IAudioProcessingObjectRT::IID {
            OFF_RT
        } else if *iid == IAudioProcessingObjectConfiguration::IID {
            OFF_CFG
        } else if *iid == IAudioSystemEffects::IID || *iid == IAudioSystemEffects2::IID {
            OFF_FX
        } else {
            *out = std::ptr::null_mut();
            return E_NOINTERFACE;
        };
        let p = base.add(off).cast::<c_void>();
        *out = p;
        // An interface of the aggregate counts on the outer object.
        let o = object(p, off).outer;
        (outer_vtbl(o).AddRef)(o);
        S_OK
    }
}

unsafe extern "system" fn nd_add_ref(this: *mut c_void) -> u32 {
    // SAFETY: `this` is the object itself.
    let o = unsafe { object(this, 0) };
    o.refs.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn nd_release(this: *mut c_void) -> u32 {
    // SAFETY: `this` is the object itself.
    let o = unsafe { object(this, 0) };
    let left = o.refs.fetch_sub(1, Ordering::AcqRel) - 1;
    if left == 0 {
        // SAFETY: the last reference is gone; the box came from `create`.
        drop(unsafe { Box::from_raw(this.cast::<Aggregate>()) });
    }
    left
}

static UNKNOWN_VTBL: IUnknown_Vtbl = IUnknown_Vtbl {
    QueryInterface: nd_query,
    AddRef: nd_add_ref,
    Release: nd_release,
};

// --- Delegating IUnknown (one per vtable offset) ------------------------

unsafe extern "system" fn d_query<const OFF: usize>(
    this: *mut c_void,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    // SAFETY: `this` was handed out for the field at OFF; the outer object
    // outlives the aggregate.
    unsafe {
        let o = object(this, OFF).outer;
        (outer_vtbl(o).QueryInterface)(o, iid, out)
    }
}

unsafe extern "system" fn d_add_ref<const OFF: usize>(this: *mut c_void) -> u32 {
    // SAFETY: as in `d_query`.
    unsafe {
        let o = object(this, OFF).outer;
        (outer_vtbl(o).AddRef)(o)
    }
}

unsafe extern "system" fn d_release<const OFF: usize>(this: *mut c_void) -> u32 {
    // SAFETY: as in `d_query`.
    unsafe {
        let o = object(this, OFF).outer;
        (outer_vtbl(o).Release)(o)
    }
}

const fn delegating<const OFF: usize>() -> IUnknown_Vtbl {
    IUnknown_Vtbl {
        QueryInterface: d_query::<OFF>,
        AddRef: d_add_ref::<OFF>,
        Release: d_release::<OFF>,
    }
}

// --- IAudioProcessingObject ---------------------------------------------

/// Forwards a call to the inner object's interface `$field`.
macro_rules! forward {
    ($this:ident, $off:expr, $field:ident, $method:ident $(, $arg:expr)*) => {{
        // SAFETY: `$this` was handed out for the field at `$off`; the inner
        // object lives as long as the aggregate.
        unsafe {
            let o = object($this, $off);
            (Interface::vtable(&o.$field).$method)(o.$field.as_raw() $(, $arg)*)
        }
    }};
}

unsafe extern "system" fn apo_reset(this: *mut c_void) -> HRESULT {
    forward!(this, OFF_APO, inner_apo, Reset)
}
unsafe extern "system" fn apo_latency(this: *mut c_void, t: *mut i64) -> HRESULT {
    forward!(this, OFF_APO, inner_apo, GetLatency, t)
}
unsafe extern "system" fn apo_registration(
    this: *mut c_void,
    p: *mut *mut APO_REG_PROPERTIES,
) -> HRESULT {
    forward!(this, OFF_APO, inner_apo, GetRegistrationProperties, p)
}
unsafe extern "system" fn apo_initialize(this: *mut c_void, n: u32, data: *const u8) -> HRESULT {
    forward!(this, OFF_APO, inner_apo, Initialize, n, data)
}
unsafe extern "system" fn apo_input(
    this: *mut c_void,
    opposite: *mut c_void,
    requested: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    forward!(
        this,
        OFF_APO,
        inner_apo,
        IsInputFormatSupported,
        opposite,
        requested,
        out
    )
}
unsafe extern "system" fn apo_output(
    this: *mut c_void,
    opposite: *mut c_void,
    requested: *mut c_void,
    out: *mut *mut c_void,
) -> HRESULT {
    forward!(
        this,
        OFF_APO,
        inner_apo,
        IsOutputFormatSupported,
        opposite,
        requested,
        out
    )
}
unsafe extern "system" fn apo_channels(this: *mut c_void, n: *mut u32) -> HRESULT {
    forward!(this, OFF_APO, inner_apo, GetInputChannelCount, n)
}

static APO_VTBL: IAudioProcessingObject_Vtbl = IAudioProcessingObject_Vtbl {
    base__: delegating::<OFF_APO>(),
    Reset: apo_reset,
    GetLatency: apo_latency,
    GetRegistrationProperties: apo_registration,
    Initialize: apo_initialize,
    IsInputFormatSupported: apo_input,
    IsOutputFormatSupported: apo_output,
    GetInputChannelCount: apo_channels,
};

// --- IAudioProcessingObjectRT -------------------------------------------

unsafe extern "system" fn rt_process(
    this: *mut c_void,
    nin: u32,
    inputs: *const *const APO_CONNECTION_PROPERTY,
    nout: u32,
    outputs: *mut *mut APO_CONNECTION_PROPERTY,
) {
    forward!(this, OFF_RT, inner_rt, APOProcess, nin, inputs, nout, outputs);
}
unsafe extern "system" fn rt_input_frames(this: *mut c_void, n: u32) -> u32 {
    forward!(this, OFF_RT, inner_rt, CalcInputFrames, n)
}
unsafe extern "system" fn rt_output_frames(this: *mut c_void, n: u32) -> u32 {
    forward!(this, OFF_RT, inner_rt, CalcOutputFrames, n)
}

static RT_VTBL: IAudioProcessingObjectRT_Vtbl = IAudioProcessingObjectRT_Vtbl {
    base__: delegating::<OFF_RT>(),
    APOProcess: rt_process,
    CalcInputFrames: rt_input_frames,
    CalcOutputFrames: rt_output_frames,
};

// --- IAudioProcessingObjectConfiguration --------------------------------

unsafe extern "system" fn cfg_lock(
    this: *mut c_void,
    nin: u32,
    inputs: *const *const APO_CONNECTION_DESCRIPTOR,
    nout: u32,
    outputs: *const *const APO_CONNECTION_DESCRIPTOR,
) -> HRESULT {
    forward!(
        this,
        OFF_CFG,
        inner_cfg,
        LockForProcess,
        nin,
        inputs,
        nout,
        outputs
    )
}
unsafe extern "system" fn cfg_unlock(this: *mut c_void) -> HRESULT {
    forward!(this, OFF_CFG, inner_cfg, UnlockForProcess)
}

static CFG_VTBL: IAudioProcessingObjectConfiguration_Vtbl =
    IAudioProcessingObjectConfiguration_Vtbl {
        base__: delegating::<OFF_CFG>(),
        LockForProcess: cfg_lock,
        UnlockForProcess: cfg_unlock,
    };

// --- IAudioSystemEffects(2) ---------------------------------------------

unsafe extern "system" fn fx_effects(
    this: *mut c_void,
    effects: *mut *mut GUID,
    count: *mut u32,
    event: HANDLE,
) -> HRESULT {
    forward!(
        this,
        OFF_FX,
        inner_fx,
        GetEffectsList,
        effects,
        count,
        event
    )
}

static FX_VTBL: IAudioSystemEffects2_Vtbl = IAudioSystemEffects2_Vtbl {
    base__: IAudioSystemEffects_Vtbl {
        base__: delegating::<OFF_FX>(),
    },
    GetEffectsList: fx_effects,
};
