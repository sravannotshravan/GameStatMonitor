//! Game audio for recordings: Windows loopback capture of the default output device (what you
//! hear), written as raw PCM into a named pipe that FFmpeg reads. The few COM calls needed are
//! made through small hand-written interface tables, so no extra libraries are pulled in.

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Media::Audio::WAVEFORMATEX;
use windows_sys::Win32::Storage::FileSystem::{CreateFileW, WriteFile, FILE_GENERIC_READ, OPEN_EXISTING, PIPE_ACCESS_OUTBOUND};
use windows_sys::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows_sys::Win32::System::Pipes::{ConnectNamedPipe, CreateNamedPipeW, PIPE_TYPE_BYTE, PIPE_WAIT};

type Ptr = *mut c_void;

#[repr(C)]
struct IUnknownVtbl {
    _query_interface: usize,
    _add_ref: usize,
    release: unsafe extern "system" fn(Ptr) -> u32,
}
#[repr(C)]
struct EnumeratorVtbl {
    base: IUnknownVtbl,
    _enum_audio_endpoints: usize,
    get_default_audio_endpoint: unsafe extern "system" fn(Ptr, i32, i32, *mut Ptr) -> HRESULT,
}
#[repr(C)]
struct DeviceVtbl {
    base: IUnknownVtbl,
    activate: unsafe extern "system" fn(Ptr, *const GUID, u32, *const c_void, *mut Ptr) -> HRESULT,
}
#[repr(C)]
struct ClientVtbl {
    base: IUnknownVtbl,
    initialize: unsafe extern "system" fn(Ptr, i32, u32, i64, i64, *const WAVEFORMATEX, *const GUID) -> HRESULT,
    _get_buffer_size: usize,
    _get_stream_latency: usize,
    _get_current_padding: usize,
    _is_format_supported: usize,
    get_mix_format: unsafe extern "system" fn(Ptr, *mut *mut WAVEFORMATEX) -> HRESULT,
    _get_device_period: usize,
    start: unsafe extern "system" fn(Ptr) -> HRESULT,
    stop: unsafe extern "system" fn(Ptr) -> HRESULT,
    _reset: usize,
    _set_event_handle: usize,
    get_service: unsafe extern "system" fn(Ptr, *const GUID, *mut Ptr) -> HRESULT,
}
#[repr(C)]
struct CaptureVtbl {
    base: IUnknownVtbl,
    get_buffer: unsafe extern "system" fn(Ptr, *mut *mut u8, *mut u32, *mut u32, *mut u64, *mut u64) -> HRESULT,
    release_buffer: unsafe extern "system" fn(Ptr, u32) -> HRESULT,
    get_next_packet_size: unsafe extern "system" fn(Ptr, *mut u32) -> HRESULT,
}

unsafe fn vt<'a, T>(p: Ptr) -> &'a T {
    unsafe { &**(p as *mut *const T) }
}
unsafe fn release(p: Ptr) {
    if !p.is_null() {
        unsafe { (vt::<IUnknownVtbl>(p).release)(p) };
    }
}

const CLSID_MM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xBCDE0395_E52F_467C_8E3D_C4579291692E);
const IID_IMM_DEVICE_ENUMERATOR: GUID = GUID::from_u128(0xA95664D2_9614_4F35_A746_DE8DB63617E6);
const IID_IAUDIO_CLIENT: GUID = GUID::from_u128(0x1CB9AD4C_DBFA_4C32_B178_C2F568A703B2);
const IID_IAUDIO_CAPTURE_CLIENT: GUID = GUID::from_u128(0xC8ADBD64_E71E_48A0_A4DE_185C395CD317);
const CLSCTX_ALL: u32 = 0x17;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;

/// The PCM format FFmpeg should expect on the pipe.
#[derive(Clone, Debug)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
    /// FFmpeg's raw format name, e.g. "f32le".
    pub sample_fmt: &'static str,
}

pub struct Loopback {
    pub pipe: String,
    pub format: Format,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Loopback {
    /// Open the default output device for loopback and create the pipe. Capture starts once
    /// FFmpeg connects to the pipe.
    pub fn start() -> Result<Loopback, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let pipe = format!(r"\\.\pipe\gsm-audio-{}-{}", std::process::id(), Instant::now().elapsed().as_nanos() ^ rand_seed());
        let (tx, rx) = mpsc::channel::<Result<Format, String>>();
        let (st, name) = (stop.clone(), pipe.clone());
        let thread = std::thread::spawn(move || unsafe { run(&name, &st, tx) });
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(format)) => Ok(Loopback { pipe, format, stop, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("audio device did not respond".into()),
        }
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // If FFmpeg never connected, connect ourselves so the waiting thread can finish.
        let w: Vec<u16> = self.pipe.encode_utf16().chain(Some(0)).collect();
        let h = unsafe { CreateFileW(w.as_ptr(), FILE_GENERIC_READ, 0, std::ptr::null(), OPEN_EXISTING, 0, std::ptr::null_mut()) };
        if h != INVALID_HANDLE_VALUE {
            unsafe { CloseHandle(h) };
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn rand_seed() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
}

unsafe fn run(pipe_name: &str, stop: &AtomicBool, tx: mpsc::Sender<Result<Format, String>>) {
    unsafe {
        CoInitializeEx(std::ptr::null(), 0); // COINIT_MULTITHREADED
        let (mut en, mut dev, mut client, mut cap): (Ptr, Ptr, Ptr, Ptr) =
            (std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        let mut fmt: *mut WAVEFORMATEX = std::ptr::null_mut();
        let mut pipe: HANDLE = INVALID_HANDLE_VALUE;
        let fail = |e: &str| {
            let _ = tx.send(Err(e.to_string()));
        };
        'setup: {
            if CoCreateInstance(&CLSID_MM_DEVICE_ENUMERATOR, std::ptr::null_mut(), CLSCTX_ALL, &IID_IMM_DEVICE_ENUMERATOR, &mut en) < 0 {
                fail("no audio device enumerator");
                break 'setup;
            }
            // eRender, eConsole: the default playback device.
            if (vt::<EnumeratorVtbl>(en).get_default_audio_endpoint)(en, 0, 0, &mut dev) < 0 {
                fail("no default playback device");
                break 'setup;
            }
            if (vt::<DeviceVtbl>(dev).activate)(dev, &IID_IAUDIO_CLIENT, CLSCTX_ALL, std::ptr::null(), &mut client) < 0 {
                fail("could not open the playback device");
                break 'setup;
            }
            let cv = vt::<ClientVtbl>(client);
            if (cv.get_mix_format)(client, &mut fmt) < 0 || fmt.is_null() {
                fail("could not read the audio format");
                break 'setup;
            }
            let f = &*fmt;
            let sample_fmt = match f.wBitsPerSample {
                32 => "f32le",
                16 => "s16le",
                24 => "s24le",
                _ => {
                    fail("unsupported audio format");
                    break 'setup;
                }
            };
            if (cv.initialize)(client, 0, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, fmt, std::ptr::null()) < 0 {
                fail("could not start loopback capture");
                break 'setup;
            }
            if (cv.get_service)(client, &IID_IAUDIO_CAPTURE_CLIENT, &mut cap) < 0 {
                fail("no capture service");
                break 'setup;
            }
            let w: Vec<u16> = pipe_name.encode_utf16().chain(Some(0)).collect();
            pipe = CreateNamedPipeW(w.as_ptr(), PIPE_ACCESS_OUTBOUND, PIPE_TYPE_BYTE | PIPE_WAIT, 1, 1 << 20, 0, 0, std::ptr::null());
            if pipe == INVALID_HANDLE_VALUE {
                fail("could not create the audio pipe");
                break 'setup;
            }
            let rate = f.nSamplesPerSec;
            let block = f.nBlockAlign as usize;
            let _ = tx.send(Ok(Format { rate, channels: f.nChannels, sample_fmt }));

            // Wait for FFmpeg to open the pipe (or for stop() to open it).
            ConnectNamedPipe(pipe, std::ptr::null_mut());
            if stop.load(Ordering::Relaxed) {
                break 'setup;
            }
            (cv.start)(client);
            let capv = vt::<CaptureVtbl>(cap);
            let t0 = Instant::now();
            let mut written: u64 = 0;
            let silence = vec![0u8; block * 4800];
            let write = |bytes: &[u8]| -> bool {
                let mut done = 0u32;
                WriteFile(pipe, bytes.as_ptr(), bytes.len() as u32, &mut done, std::ptr::null_mut()) != 0
            };
            'capture: while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
                let mut got = false;
                loop {
                    let mut next = 0u32;
                    if (capv.get_next_packet_size)(cap, &mut next) < 0 || next == 0 {
                        break;
                    }
                    let (mut data, mut frames, mut flags) = (std::ptr::null_mut::<u8>(), 0u32, 0u32);
                    if (capv.get_buffer)(cap, &mut data, &mut frames, &mut flags, std::ptr::null_mut(), std::ptr::null_mut()) < 0 {
                        break;
                    }
                    let len = frames as usize * block;
                    let ok = if flags & AUDCLNT_BUFFERFLAGS_SILENT != 0 || data.is_null() {
                        let mut left = len;
                        let mut ok = true;
                        while left > 0 && ok {
                            let n = left.min(silence.len());
                            ok = write(&silence[..n]);
                            left -= n;
                        }
                        ok
                    } else {
                        write(std::slice::from_raw_parts(data, len))
                    };
                    (capv.release_buffer)(cap, frames);
                    if !ok {
                        break 'capture; // FFmpeg closed the pipe
                    }
                    written += frames as u64;
                    got = true;
                }
                // Nothing playing: Windows sends no packets, so fill silence to keep the audio
                // track as long as the video.
                if !got {
                    let due = (t0.elapsed().as_secs_f64() * rate as f64) as u64;
                    if due > written + rate as u64 / 20 {
                        let mut missing = (due - written) as usize;
                        while missing > 0 {
                            let n = missing.min(silence.len() / block);
                            if !write(&silence[..n * block]) {
                                break 'capture;
                            }
                            written += n as u64;
                            missing -= n;
                        }
                    }
                }
            }
            (cv.stop)(client);
        }
        if pipe != INVALID_HANDLE_VALUE {
            CloseHandle(pipe);
        }
        if !fmt.is_null() {
            CoTaskMemFree(fmt as *const c_void);
        }
        release(cap);
        release(client);
        release(dev);
        release(en);
        CoUninitialize();
    }
}
