use std::ffi::c_void;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const BYTES_PER_FRAME: usize = 4;

const COINIT_MULTITHREADED: u32 = 0x0;
const AUDCLNT_SHAREMODE_SHARED: u32 = 0;
const AUDCLNT_STREAMFLAGS_LOOPBACK: u32 = 0x0002_0000;
const AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM: u32 = 0x8000_0000;
const AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
const AUDCLNT_BUFFERFLAGS_SILENT: u32 = 0x2;
const AUDCLNT_ACTIVATION_TYPE_PROCESS_LOOPBACK: u32 = 1;
const PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE: u32 = 0;
const VT_BLOB: u16 = 65;
const INFINITE: u32 = 0xFFFF_FFFF;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

const IID_IUNKNOWN: Guid = Guid {
    data1: 0x0000_0000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const IID_IAGILEOBJECT: Guid = Guid {
    data1: 0x94EA_2B94,
    data2: 0xE9CC,
    data3: 0x49E0,
    data4: [0xC0, 0xFF, 0xEE, 0x64, 0xCA, 0x8F, 0x5B, 0x90],
};

const IID_IACTIVATEAUDIOINTERFACECOMPLETIONHANDLER: Guid = Guid {
    data1: 0x41D9_49AB,
    data2: 0x9862,
    data3: 0x444A,
    data4: [0x80, 0xF6, 0xC2, 0x61, 0x33, 0x4D, 0xA5, 0xEB],
};

const IID_IAUDIOCLIENT: Guid = Guid {
    data1: 0x1CB9_AD4C,
    data2: 0xDBFA,
    data3: 0x4C32,
    data4: [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
};

const IID_IAUDIOCAPTURECLIENT: Guid = Guid {
    data1: 0xC8AD_BD64,
    data2: 0xE71E,
    data3: 0x48A0,
    data4: [0xA4, 0xDE, 0x18, 0x5C, 0x39, 0x5C, 0xD3, 0x17],
};

// "VAD\\Process_Loopback\0"
const VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK: &[u16] = &[
    b'V' as u16,
    b'A' as u16,
    b'D' as u16,
    b'\\' as u16,
    b'P' as u16,
    b'r' as u16,
    b'o' as u16,
    b'c' as u16,
    b'e' as u16,
    b's' as u16,
    b's' as u16,
    b'_' as u16,
    b'L' as u16,
    b'o' as u16,
    b'o' as u16,
    b'p' as u16,
    b'b' as u16,
    b'a' as u16,
    b'c' as u16,
    b'k' as u16,
    0,
];

#[repr(C)]
struct AudioClientActivationParams {
    activation_type: u32,
    target_process_id: u32,
    process_loopback_mode: u32,
}

#[repr(C)]
struct Blob {
    cb_size: u32,
    p_blob_data: *mut u8,
}

#[repr(C)]
pub struct PropVariantBlob {
    vt: u16,
    w_reserved1: u16,
    w_reserved2: u16,
    w_reserved3: u16,
    blob: Blob,
}

const _: () = assert!(std::mem::size_of::<PropVariantBlob>() == 24);
const _: () = assert!(std::mem::size_of::<AudioClientActivationParams>() == 12);

#[repr(C, packed(1))]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct CompletionHandlerVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    activate_completed: unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32,
}

#[repr(C)]
struct CompletionHandler {
    vtbl: *const CompletionHandlerVtbl,
    ref_count: AtomicU32,
    event: *mut c_void,
}

static COMPLETION_VTBL: CompletionHandlerVtbl = CompletionHandlerVtbl {
    query_interface: handler_query_interface,
    add_ref: handler_add_ref,
    release: handler_release,
    activate_completed: handler_activate_completed,
};

unsafe extern "system" fn handler_query_interface(
    this: *mut c_void,
    riid: *const Guid,
    ppv: *mut *mut c_void,
) -> i32 {
    if ppv.is_null() || riid.is_null() {
        return -2147467261i32; // E_POINTER
    }
    let id = unsafe { *riid };
    if id == IID_IUNKNOWN
        || id == IID_IAGILEOBJECT
        || id == IID_IACTIVATEAUDIOINTERFACECOMPLETIONHANDLER
    {
        unsafe {
            *ppv = this;
        }
        unsafe { handler_add_ref(this) };
        0
    } else {
        unsafe {
            *ppv = std::ptr::null_mut();
        }
        -2147467262i32 // E_NOINTERFACE
    }
}

unsafe extern "system" fn handler_add_ref(this: *mut c_void) -> u32 {
    let handler = unsafe { &*(this as *const CompletionHandler) };
    handler.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn handler_release(this: *mut c_void) -> u32 {
    let handler = unsafe { &*(this as *const CompletionHandler) };
    let prev = handler.ref_count.fetch_sub(1, Ordering::Release);
    if prev == 1 {
        std::sync::atomic::fence(Ordering::Acquire);
        unsafe {
            drop(Box::from_raw(this as *mut CompletionHandler));
        }
    }
    prev - 1
}

unsafe extern "system" fn handler_activate_completed(
    this: *mut c_void,
    _operation: *mut c_void,
) -> i32 {
    let handler = unsafe { &*(this as *const CompletionHandler) };
    unsafe {
        SetEvent(handler.event);
    }
    0
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
    fn CoUninitialize();
}

#[link(name = "mmdevapi")]
unsafe extern "system" {
    fn ActivateAudioInterfaceAsync(
        device_interface_path: *const u16,
        riid: *const Guid,
        activation_params: *const PropVariantBlob,
        completion_handler: *mut c_void,
        activation_operation: *mut *mut c_void,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateEventW(
        lp_event_attributes: *mut c_void,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn SetEvent(h_event: *mut c_void) -> i32;
    fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
}

unsafe fn vtable_entry(obj: *mut c_void, idx: usize) -> *const c_void {
    let vtbl = unsafe { *(obj as *const *const *const c_void) };
    unsafe { *vtbl.add(idx) }
}

unsafe fn com_release(obj: *mut c_void) {
    if !obj.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 =
            unsafe { std::mem::transmute(vtable_entry(obj, 2)) };
        unsafe { f(obj) };
    }
}

struct ComObj(*mut c_void);

impl Drop for ComObj {
    fn drop(&mut self) {
        unsafe {
            com_release(self.0);
        }
    }
}

struct EventHandle(*mut c_void);

impl Drop for EventHandle {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

struct ComInitGuard(bool);

impl Drop for ComInitGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Computes how many zero-filled PCM frames to pad to keep `frames_written` aligned with wall-clock `elapsed`.
pub fn compute_silence_frames_to_pad(
    elapsed: Duration,
    frames_written: u64,
    incoming_frames: u64,
    sample_rate: u32,
) -> u64 {
    let expected = ((elapsed.as_secs_f64() * f64::from(sample_rate)).round()) as u64;
    if incoming_frames > 0 {
        let after_packet = frames_written.saturating_add(incoming_frames);
        let tolerance = u64::from(sample_rate / 50); // 20ms
        if expected > after_packet.saturating_add(tolerance) {
            return expected - after_packet;
        }
        0
    } else {
        let tolerance = u64::from(sample_rate / 100); // 10ms
        if expected > frames_written.saturating_add(tolerance) {
            return expected - frames_written;
        }
        0
    }
}

fn write_silence_frames(writer: &mut BufWriter<File>, mut frames: u64) -> Result<(), String> {
    const CHUNK: [u8; 4096] = [0u8; 4096];
    let max_frames_per_chunk = (CHUNK.len() / BYTES_PER_FRAME) as u64;
    while frames > 0 {
        let batch = frames.min(max_frames_per_chunk);
        let bytes = (batch as usize) * BYTES_PER_FRAME;
        writer
            .write_all(&CHUNK[..bytes])
            .map_err(|e| format!("写入静音帧失败：{e}"))?;
        frames -= batch;
    }
    Ok(())
}

/// Captures isolated WASAPI Process Tree Loopback PCM (`s16le`, 48kHz, stereo) for a target PID.
pub struct WasapiLoopbackCapture {
    stop_flag: Arc<AtomicBool>,
    recording_t0: Arc<Mutex<Option<Instant>>>,
    worker: Option<JoinHandle<Result<u64, String>>>,
}

impl WasapiLoopbackCapture {
    pub fn start(pid: u32, pcm_output_path: &Path) -> Result<Self, String> {
        let output_path = pcm_output_path.to_path_buf();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let recording_t0 = Arc::new(Mutex::new(None));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();

        let stop_worker = Arc::clone(&stop_flag);
        let t0_worker = Arc::clone(&recording_t0);

        let worker = thread::spawn(move || {
            run_capture_loop(pid, &output_path, stop_worker, t0_worker, ready_tx)
        });

        match ready_rx.recv_timeout(Duration::from_secs(12)) {
            Ok(Ok(())) => Ok(Self {
                stop_flag,
                recording_t0,
                worker: Some(worker),
            }),
            Ok(Err(err)) => {
                stop_flag.store(true, Ordering::Release);
                let _ = worker.join();
                Err(err)
            }
            Err(_) => {
                stop_flag.store(true, Ordering::Release);
                let _ = worker.join();
                Err("WASAPI 进程音频回环初始化超时".into())
            }
        }
    }

    pub fn begin_recording(&self, t0: Instant) {
        *self.recording_t0.lock().unwrap() = Some(t0);
    }

    pub fn stop(mut self) -> Result<u64, String> {
        self.stop_flag.store(true, Ordering::Release);
        match self.worker.take() {
            Some(handle) => handle
                .join()
                .map_err(|_| "WASAPI 音频采集线程异常退出".to_owned())?,
            None => Ok(0),
        }
    }
}

impl Drop for WasapiLoopbackCapture {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn run_capture_loop(
    pid: u32,
    output_path: &Path,
    stop_flag: Arc<AtomicBool>,
    recording_t0: Arc<Mutex<Option<Instant>>>,
    ready_tx: mpsc::Sender<Result<(), String>>,
) -> Result<u64, String> {
    let init_res = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
    // S_OK (0) or S_FALSE (1) both require CoUninitialize; RPC_E_CHANGED_MODE does not.
    let _com_guard = ComInitGuard(init_res == 0 || init_res == 1);
    if init_res < 0 && init_res != -2147417850i32 {
        let msg = format!("COM 初始化失败：0x{:08X}", init_res as u32);
        let _ = ready_tx.send(Err(msg.clone()));
        return Err(msg);
    }

    let (audio_client, capture_client) = match activate_loopback_client(pid) {
        Ok(pair) => pair,
        Err(err) => {
            let _ = ready_tx.send(Err(err.clone()));
            return Err(err);
        }
    };

    let file = match File::create(output_path) {
        Ok(f) => f,
        Err(err) => {
            let msg = format!("创建临时音频文件 {} 失败：{err}", output_path.display());
            let _ = ready_tx.send(Err(msg.clone()));
            return Err(msg);
        }
    };
    let mut writer = BufWriter::new(file);

    let start_fn: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(vtable_entry(audio_client.0, 10)) };
    let hr_start = unsafe { start_fn(audio_client.0) };
    if hr_start < 0 {
        let msg = format!("IAudioClient::Start 失败：0x{:08X}", hr_start as u32);
        let _ = ready_tx.send(Err(msg.clone()));
        return Err(msg);
    }

    let _ = ready_tx.send(Ok(()));

    let get_next_packet: unsafe extern "system" fn(*mut c_void, *mut u32) -> i32 =
        unsafe { std::mem::transmute(vtable_entry(capture_client.0, 5)) };
    let get_buffer: unsafe extern "system" fn(
        *mut c_void,
        *mut *mut u8,
        *mut u32,
        *mut u32,
        *mut u64,
        *mut u64,
    ) -> i32 = unsafe { std::mem::transmute(vtable_entry(capture_client.0, 3)) };
    let release_buffer: unsafe extern "system" fn(*mut c_void, u32) -> i32 =
        unsafe { std::mem::transmute(vtable_entry(capture_client.0, 4)) };

    let mut frames_written = 0u64;
    let silence_buf = vec![0u8; 48_000 * BYTES_PER_FRAME];

    while !stop_flag.load(Ordering::Acquire) {
        let t0_opt = *recording_t0.lock().unwrap();
        let mut packet_frames = 0u32;
        let hr = unsafe { get_next_packet(capture_client.0, &mut packet_frames) };
        if hr < 0 {
            break;
        }
        while packet_frames > 0 {
            let mut data_ptr = std::ptr::null_mut();
            let mut num_frames = 0u32;
            let mut flags = 0u32;
            let hr_buf = unsafe {
                get_buffer(
                    capture_client.0,
                    &mut data_ptr,
                    &mut num_frames,
                    &mut flags,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if hr_buf < 0 {
                break;
            }
            if let Some(t0) = t0_opt {
                let pad = compute_silence_frames_to_pad(
                    t0.elapsed(),
                    frames_written,
                    u64::from(num_frames),
                    SAMPLE_RATE,
                );
                if pad > 0 {
                    write_silence_frames(&mut writer, pad)?;
                    frames_written += pad;
                }
                let byte_len = (num_frames as usize) * BYTES_PER_FRAME;
                if (flags & AUDCLNT_BUFFERFLAGS_SILENT) != 0 || data_ptr.is_null() {
                    if byte_len <= silence_buf.len() {
                        writer
                            .write_all(&silence_buf[..byte_len])
                            .map_err(|e| format!("写入静音 PCM 失败：{e}"))?;
                    } else {
                        write_silence_frames(&mut writer, u64::from(num_frames))?;
                    }
                } else {
                    let slice = unsafe { std::slice::from_raw_parts(data_ptr, byte_len) };
                    writer
                        .write_all(slice)
                        .map_err(|e| format!("写入音频 PCM 失败：{e}"))?;
                }
                frames_written += u64::from(num_frames);
            }
            unsafe {
                release_buffer(capture_client.0, num_frames);
            }
            packet_frames = 0;
            if unsafe { get_next_packet(capture_client.0, &mut packet_frames) } < 0 {
                break;
            }
        }

        if let Some(t0) = t0_opt {
            let pad = compute_silence_frames_to_pad(t0.elapsed(), frames_written, 0, SAMPLE_RATE);
            if pad > 0 {
                write_silence_frames(&mut writer, pad)?;
                frames_written += pad;
            }
        }

        thread::sleep(Duration::from_millis(5));
    }

    if let Some(t0) = *recording_t0.lock().unwrap() {
        let expected = ((t0.elapsed().as_secs_f64() * f64::from(SAMPLE_RATE)).round()) as u64;
        if expected > frames_written {
            write_silence_frames(&mut writer, expected - frames_written)?;
            frames_written = expected;
        }
    }

    writer.flush().map_err(|e| format!("刷新音频流失败：{e}"))?;
    let stop_fn: unsafe extern "system" fn(*mut c_void) -> i32 =
        unsafe { std::mem::transmute(vtable_entry(audio_client.0, 11)) };
    unsafe {
        stop_fn(audio_client.0);
    }
    Ok(frames_written)
}

fn activate_loopback_client(pid: u32) -> Result<(ComObj, ComObj), String> {
    let event = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
    if event.is_null() {
        return Err("创建 WASAPI 激活事件失败".into());
    }
    let _event_guard = EventHandle(event);

    let handler_raw = Box::into_raw(Box::new(CompletionHandler {
        vtbl: &COMPLETION_VTBL,
        ref_count: AtomicU32::new(1),
        event,
    }));
    let _handler_guard = ComObj(handler_raw as *mut c_void);

    let mut params = AudioClientActivationParams {
        activation_type: AUDCLNT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        target_process_id: pid,
        process_loopback_mode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
    };
    let prop_variant = PropVariantBlob {
        vt: VT_BLOB,
        w_reserved1: 0,
        w_reserved2: 0,
        w_reserved3: 0,
        blob: Blob {
            cb_size: std::mem::size_of::<AudioClientActivationParams>() as u32,
            p_blob_data: &mut params as *mut AudioClientActivationParams as *mut u8,
        },
    };

    let mut async_op: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK.as_ptr(),
            &IID_IAUDIOCLIENT,
            &prop_variant,
            handler_raw as *mut c_void,
            &mut async_op,
        )
    };
    if hr < 0 {
        return Err(format!(
            "ActivateAudioInterfaceAsync 失败（需要 Windows 10 20348+ / Windows 11）：0x{:08X}",
            hr as u32
        ));
    }
    let op_guard = ComObj(async_op);

    let wait_res = unsafe { WaitForSingleObject(event, 10_000) };
    if wait_res != 0 && wait_res != INFINITE {
        return Err("等待 WASAPI 进程回环接口激活超时".into());
    }

    let get_result_fn: unsafe extern "system" fn(
        *mut c_void,
        *mut i32,
        *mut *mut c_void,
    ) -> i32 = unsafe { std::mem::transmute(vtable_entry(op_guard.0, 3)) };
    let mut activate_hr = 0i32;
    let mut client_raw: *mut c_void = std::ptr::null_mut();
    let hr_res = unsafe { get_result_fn(op_guard.0, &mut activate_hr, &mut client_raw) };
    if hr_res < 0 || activate_hr < 0 || client_raw.is_null() {
        return Err(format!(
            "GetActivateResult 失败：hr=0x{:08X}, activate=0x{:08X}",
            hr_res as u32, activate_hr as u32
        ));
    }
    let audio_client = ComObj(client_raw);

    let wfx = WaveFormatEx {
        w_format_tag: 1, // WAVE_FORMAT_PCM
        n_channels: CHANNELS,
        n_samples_per_sec: SAMPLE_RATE,
        n_avg_bytes_per_sec: SAMPLE_RATE * u32::from(CHANNELS) * 2,
        n_block_align: CHANNELS * 2,
        w_bits_per_sample: 16,
        cb_size: 0,
    };

    let init_fn: unsafe extern "system" fn(
        *mut c_void,
        u32,
        u32,
        i64,
        i64,
        *const WaveFormatEx,
        *const Guid,
    ) -> i32 = unsafe { std::mem::transmute(vtable_entry(audio_client.0, 3)) };

    let mut hr_init = unsafe {
        init_fn(
            audio_client.0,
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK,
            200_000, // 20ms in 100ns units
            0,
            &wfx,
            std::ptr::null(),
        )
    };
    if hr_init < 0 {
        hr_init = unsafe {
            init_fn(
                audio_client.0,
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK
                    | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                    | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                200_000,
                0,
                &wfx,
                std::ptr::null(),
            )
        };
    }
    if hr_init < 0 {
        return Err(format!("IAudioClient::Initialize 失败：0x{:08X}", hr_init as u32));
    }

    let get_service_fn: unsafe extern "system" fn(
        *mut c_void,
        *const Guid,
        *mut *mut c_void,
    ) -> i32 = unsafe { std::mem::transmute(vtable_entry(audio_client.0, 14)) };
    let mut capture_raw: *mut c_void = std::ptr::null_mut();
    let hr_svc = unsafe { get_service_fn(audio_client.0, &IID_IAUDIOCAPTURECLIENT, &mut capture_raw) };
    if hr_svc < 0 || capture_raw.is_null() {
        return Err(format!(
            "GetService(IAudioCaptureClient) 失败：0x{:08X}",
            hr_svc as u32
        ));
    }
    Ok((audio_client, ComObj(capture_raw)))
}
