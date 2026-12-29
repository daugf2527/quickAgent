//! Linux: PulseAudio or PipeWire's PulseAudio compatibility service. No build-time ALSA dependency.
use super::*;
use libloading::{Library, Symbol};
use std::{
    ffi::{c_char, c_void},
    ptr,
};
#[repr(C)]
struct SampleSpec {
    format: i32,
    rate: u32,
    channels: u8,
}
#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}
type Open = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    i32,
    *const c_char,
    *const c_char,
    *const SampleSpec,
    *const c_void,
    *const BufferAttr,
    *mut i32,
) -> *mut c_void;
type Free = unsafe extern "C" fn(*mut c_void);
type Read = unsafe extern "C" fn(*mut c_void, *mut c_void, usize, *mut i32) -> i32;
type Write = unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut i32) -> i32;

pub(super) fn start(
    ctrl: Arc<Control>,
    tx: mpsc::Sender<Audio>,
    rx: mpsc::Receiver<Audio>,
    fail: mpsc::UnboundedSender<String>,
) -> Result<(), String> {
    for (mic, speaker) in [(Some(tx), None), (None, Some(rx))] {
        let c = ctrl.clone();
        let report = fail.clone();
        std::thread::Builder::new()
            .name("hub-pulse".into())
            .spawn(move || {
                if let Err(e) = stream(c, mic, speaker) {
                    let _ = report.send(e.into());
                }
            })
            .map_err(|_| "无法启动音频线程")?;
    }
    Ok(())
}
fn stream(
    ctrl: Arc<Control>,
    mic: Option<mpsc::Sender<Audio>>,
    mut speaker: Option<mpsc::Receiver<Audio>>,
) -> Result<(), &'static str> {
    let unavailable = "未找到 PulseAudio / PipeWire 音频服务";
    // SAFETY: libpulse-simple owns the opaque handle. All use and release happen on
    // this thread while the library is loaded. Read/write buffers span exactly FRAME bytes.
    unsafe {
        let library = Library::new("libpulse-simple.so.0").map_err(|_| unavailable)?;
        let open: Symbol<Open> = library.get(b"pa_simple_new").map_err(|_| unavailable)?;
        let free: Symbol<Free> = library.get(b"pa_simple_free").map_err(|_| unavailable)?;
        let read: Symbol<Read> = library.get(b"pa_simple_read").map_err(|_| unavailable)?;
        let write: Symbol<Write> = library.get(b"pa_simple_write").map_err(|_| unavailable)?;
        let spec = SampleSpec {
            format: 3,
            rate: 16000,
            channels: 1,
        }; // PA_SAMPLE_S16LE
        let attr = BufferAttr {
            maxlength: u32::MAX,
            tlength: 1920,
            prebuf: 640,
            minreq: 640,
            fragsize: 640,
        };
        if ctrl.stopped.load(Ordering::Acquire) {
            return Ok(());
        }
        let h = open(
            ptr::null(),
            c"QuickAgent".as_ptr(),
            if mic.is_some() { 2 } else { 1 },
            ptr::null(),
            c"Hub Voice".as_ptr(),
            &spec,
            ptr::null(),
            &attr,
            ptr::null_mut(),
        );
        if h.is_null() {
            return Err(if mic.is_some() {
                "无法打开麦克风，请检查系统权限"
            } else {
                "无法打开扬声器"
            });
        }
        let mut err = false;
        while !ctrl.stopped.load(Ordering::Acquire) {
            if let Some(tx) = &mic {
                let mut bytes = vec![0u8; FRAME];
                if read(h, bytes.as_mut_ptr().cast(), FRAME, ptr::null_mut()) < 0 {
                    err = true;
                    break;
                }
                if !ctrl.muted.load(Ordering::Relaxed) {
                    let _ = tx.try_send(bytes);
                }
            } else if let Some(bytes) = speaker.as_mut().and_then(|rx| rx.blocking_recv()) {
                if write(h, bytes.as_ptr().cast(), bytes.len(), ptr::null_mut()) < 0 {
                    err = true;
                    break;
                }
            } else {
                break;
            }
        }
        free(h);
        if err {
            return Err("系统音频设备已断开");
        }
    }
    Ok(())
}
