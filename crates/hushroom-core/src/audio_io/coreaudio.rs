//! Sound through Core Audio on macOS, and through its RemoteIO output
//! unit on iOS, where there is one output device and no way to choose it.

#[cfg(target_os = "macos")]
use std::alloc::{Layout, alloc_zeroed, dealloc};
use std::{
    collections::VecDeque,
    ffi::c_void,
    ptr,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
#[cfg(target_os = "macos")]
use std::sync::atomic::AtomicI32;
#[cfg(any(target_os = "macos", test))]
use std::sync::atomic::Ordering;

#[cfg(test)]
use std::sync::atomic::AtomicUsize;

use anyhow::{Result, bail, ensure};
#[cfg(target_os = "macos")]
use anyhow::{Context as _, anyhow};

use super::Format;
#[cfg(target_os = "macos")]
use crate::voice::NAMED;

const fn fourcc(bytes: &[u8; 4]) -> u32 {
    ((bytes[0] as u32) << 24)
        | ((bytes[1] as u32) << 16)
        | ((bytes[2] as u32) << 8)
        | bytes[3] as u32
}

const K_AUDIO_UNIT_TYPE_OUTPUT: u32 = fourcc(b"auou");
#[cfg(target_os = "macos")]
const K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT: u32 = fourcc(b"ahal");
#[cfg(target_os = "macos")]
const K_AUDIO_UNIT_SUBTYPE_DEFAULT_OUTPUT: u32 = fourcc(b"def ");
#[cfg(target_os = "ios")]
const K_AUDIO_UNIT_SUBTYPE_REMOTE_IO: u32 = fourcc(b"rioc");
const K_AUDIO_UNIT_MANUFACTURER_APPLE: u32 = fourcc(b"appl");

const K_AUDIO_FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1 << 0;
const K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER: u32 = 1 << 2;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 1 << 3;

#[cfg(target_os = "macos")]
const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;
const K_AUDIO_UNIT_SCOPE_OUTPUT: u32 = 2;

const K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
const K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK: u32 = 23;
#[cfg(target_os = "macos")]
const K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE: u32 = 2000;
#[cfg(target_os = "macos")]
const K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO: u32 = 2003;
#[cfg(target_os = "macos")]
const K_AUDIO_OUTPUT_UNIT_PROPERTY_SET_INPUT_CALLBACK: u32 = 2005;

#[cfg(target_os = "macos")]
const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
#[cfg(target_os = "macos")]
const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = fourcc(b"glob");
#[cfg(target_os = "macos")]
const K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT: u32 = fourcc(b"inpt");
#[cfg(target_os = "macos")]
const K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT: u32 = fourcc(b"outp");
#[cfg(target_os = "macos")]
const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;
#[cfg(target_os = "macos")]
const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = fourcc(b"dev#");
#[cfg(target_os = "macos")]
const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE: u32 = fourcc(b"dIn ");
#[cfg(target_os = "macos")]
const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE: u32 = fourcc(b"dOut");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME: u32 = fourcc(b"name");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_LATENCY: u32 = fourcc(b"ltnc");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION: u32 = fourcc(b"slay");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_SAFETY_OFFSET: u32 = fourcc(b"saft");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE: u32 = fourcc(b"nsrt");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_ACTUAL_SAMPLE_RATE: u32 = fourcc(b"asrt");
#[cfg(target_os = "macos")]
const K_AUDIO_DEVICE_PROPERTY_BUFFER_FRAME_SIZE: u32 = fourcc(b"fsiz");

const PARAM_ERR: i32 = -50;
const DEFAULT_QUEUE: Duration = Duration::from_millis(200);
#[cfg(target_os = "ios")]
const IOS_TAIL_GRACE: Duration = Duration::from_millis(25);
#[cfg(target_os = "macos")]
const RECORDING: Duration = Duration::from_millis(200);
#[cfg(target_os = "macos")]
const INPUT_CALLBACK_FRAMES: u32 = 8192;
const NEED_MORE_INPUT: i32 = i32::from_be_bytes(*b"dfni");

type OSStatus = i32;
type AudioUnit = *mut c_void;
type AudioComponent = *mut c_void;
#[cfg(target_os = "macos")]
type AudioObjectID = u32;
#[cfg(target_os = "macos")]
type AudioDeviceID = AudioObjectID;
type AudioConverterRef = *mut c_void;

#[repr(C)]
struct AudioComponentDescription {
    component_type: u32,
    component_subtype: u32,
    component_manufacturer: u32,
    component_flags: u32,
    component_flags_mask: u32,
}

#[repr(C)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioBuffer {
    number_channels: u32,
    data_byte_size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    number_buffers: u32,
    buffers: [AudioBuffer; 1],
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct AudioObjectPropertyAddress {
    selector: u32,
    scope: u32,
    element: u32,
}

type RenderCallback =
    extern "C" fn(*mut c_void, *mut u32, *const c_void, u32, u32, *mut AudioBufferList) -> OSStatus;

#[repr(C)]
struct RenderCallbackStruct {
    input_proc: Option<RenderCallback>,
    input_proc_refcon: *mut c_void,
}

type ConverterInputCallback = extern "C" fn(
    AudioConverterRef,
    *mut u32,
    *mut AudioBufferList,
    *mut *mut c_void,
    *mut c_void,
) -> OSStatus;

#[link(name = "AudioUnit", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(
        component: AudioComponent,
        description: *const AudioComponentDescription,
    ) -> AudioComponent;
    fn AudioComponentInstanceNew(component: AudioComponent, instance: *mut AudioUnit) -> OSStatus;
    fn AudioComponentInstanceDispose(instance: AudioUnit) -> OSStatus;
    fn AudioUnitInitialize(unit: AudioUnit) -> OSStatus;
    fn AudioUnitUninitialize(unit: AudioUnit) -> OSStatus;
    fn AudioUnitSetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        data_size: u32,
    ) -> OSStatus;
    fn AudioUnitGetProperty(
        unit: AudioUnit,
        property: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        data_size: *mut u32,
    ) -> OSStatus;
    #[cfg(target_os = "macos")]
    fn AudioUnitRender(
        unit: AudioUnit,
        flags: *mut u32,
        timestamp: *const c_void,
        output_bus: u32,
        frames: u32,
        data: *mut AudioBufferList,
    ) -> OSStatus;
    fn AudioOutputUnitStart(unit: AudioUnit) -> OSStatus;
    fn AudioOutputUnitStop(unit: AudioUnit) -> OSStatus;
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioConverterNew(
        source: *const AudioStreamBasicDescription,
        destination: *const AudioStreamBasicDescription,
        converter: *mut AudioConverterRef,
    ) -> OSStatus;
    fn AudioConverterDispose(converter: AudioConverterRef) -> OSStatus;
    fn AudioConverterReset(converter: AudioConverterRef) -> OSStatus;
    fn AudioConverterFillComplexBuffer(
        converter: AudioConverterRef,
        input_callback: ConverterInputCallback,
        user_data: *mut c_void,
        output_packets: *mut u32,
        output_data: *mut AudioBufferList,
        packet_descriptions: *mut c_void,
    ) -> OSStatus;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreAudio", kind = "framework")]
unsafe extern "C" {
    fn AudioObjectGetPropertyDataSize(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
    ) -> OSStatus;
    fn AudioObjectGetPropertyData(
        object: AudioObjectID,
        address: *const AudioObjectPropertyAddress,
        qualifier_size: u32,
        qualifier: *const c_void,
        size: *mut u32,
        data: *mut c_void,
    ) -> OSStatus;
}

fn status_text(status: OSStatus) -> String {
    let bytes = status.to_be_bytes();
    if bytes.iter().all(|byte| (32..=126).contains(byte)) {
        format!(
            "{status} ('{}')",
            bytes
                .iter()
                .map(|byte| char::from(*byte))
                .collect::<String>()
        )
    } else {
        status.to_string()
    }
}

fn check(status: OSStatus, action: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        bail!("{action}: Core Audio error {}", status_text(status))
    }
}

fn lock<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Ring {
    data: Vec<u8>,
    read: usize,
    write: usize,
    len: usize,
    written: u64,
    read_total: u64,
}

impl Ring {
    fn new(capacity: usize) -> Self {
        Self {
            data: vec![0; capacity.max(1)],
            read: 0,
            write: 0,
            len: 0,
            written: 0,
            read_total: 0,
        }
    }

    fn capacity(&self) -> usize {
        self.data.len()
    }

    fn write_some(&mut self, bytes: &[u8]) -> usize {
        let count = bytes.len().min(self.capacity() - self.len);
        let first = count.min(self.capacity() - self.write);
        self.data[self.write..self.write + first].copy_from_slice(&bytes[..first]);
        let after = first;
        if after < count {
            self.data[..count - after].copy_from_slice(&bytes[after..count]);
        }
        self.write = (self.write + count) % self.capacity();
        self.len += count;
        self.written += count as u64;
        count
    }

    fn read_some(&mut self, out: &mut [u8]) -> usize {
        let count = out.len().min(self.len);
        let first = count.min(self.capacity() - self.read);
        out[..first].copy_from_slice(&self.data[self.read..self.read + first]);
        if first < count {
            out[first..count].copy_from_slice(&self.data[..count - first]);
        }
        self.read = (self.read + count) % self.capacity();
        self.len -= count;
        self.read_total += count as u64;
        count
    }

    #[cfg(any(target_os = "macos", test))]
    fn write_overwrite(&mut self, bytes: &[u8]) {
        if bytes.len() >= self.capacity() {
            self.read = 0;
            self.write = 0;
            self.len = 0;
            self.write_some(&bytes[bytes.len() - self.capacity()..]);
            return;
        }
        let overflow = (self.len + bytes.len()).saturating_sub(self.capacity());
        if overflow > 0 {
            self.read = (self.read + overflow) % self.capacity();
            self.len -= overflow;
            self.read_total += overflow as u64;
        }
        self.write_some(bytes);
    }

    fn clear(&mut self) {
        self.read_total += self.len as u64;
        self.read = self.write;
        self.len = 0;
    }
}

#[cfg(target_os = "macos")]
fn address(selector: u32, scope: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress {
        selector,
        scope,
        element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
    }
}

#[cfg(target_os = "macos")]
fn object_property<T>(object: AudioObjectID, selector: u32, scope: u32) -> Result<T> {
    let address = address(selector, scope);
    let mut value = std::mem::MaybeUninit::<T>::uninit();
    let mut size = size_of::<T>() as u32;
    // SAFETY: `value` is valid for `size` bytes and is initialized when the
    // call succeeds; the address outlives the call.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            &raw const address,
            0,
            ptr::null(),
            &raw mut size,
            value.as_mut_ptr().cast(),
        )
    };
    check(status, "could not read an audio device property")?;
    ensure!(
        size as usize == size_of::<T>(),
        "an audio device property changed size"
    );
    // SAFETY: the successful property read initialized all of `value`.
    Ok(unsafe { value.assume_init() })
}

#[cfg(target_os = "macos")]
fn object_property_size(object: AudioObjectID, selector: u32, scope: u32) -> Result<u32> {
    let address = address(selector, scope);
    let mut size = 0;
    // SAFETY: both pointers are valid for the call.
    let status = unsafe {
        AudioObjectGetPropertyDataSize(object, &raw const address, 0, ptr::null(), &raw mut size)
    };
    check(status, "could not measure an audio device property")?;
    Ok(size)
}

#[cfg(target_os = "macos")]
fn scoped(input: bool) -> u32 {
    if input {
        K_AUDIO_OBJECT_PROPERTY_SCOPE_INPUT
    } else {
        K_AUDIO_OBJECT_PROPERTY_SCOPE_OUTPUT
    }
}

#[cfg(target_os = "macos")]
fn default_device(input: bool) -> Result<AudioDeviceID> {
    let selector = if input {
        K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE
    } else {
        K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE
    };
    let device = object_property(
        K_AUDIO_OBJECT_SYSTEM_OBJECT,
        selector,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    )?;
    ensure!(device != 0, "no default audio device");
    Ok(device)
}

#[cfg(target_os = "macos")]
fn device_ids() -> Result<Vec<AudioDeviceID>> {
    let size = object_property_size(
        K_AUDIO_OBJECT_SYSTEM_OBJECT,
        K_AUDIO_HARDWARE_PROPERTY_DEVICES,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    )?;
    let count = size as usize / size_of::<AudioDeviceID>();
    let mut devices = vec![0; count];
    let address = address(
        K_AUDIO_HARDWARE_PROPERTY_DEVICES,
        K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
    );
    let mut bytes = size;
    // SAFETY: `devices` has room for `size` bytes as the property describes.
    let status = unsafe {
        AudioObjectGetPropertyData(
            K_AUDIO_OBJECT_SYSTEM_OBJECT,
            &raw const address,
            0,
            ptr::null(),
            &raw mut bytes,
            devices.as_mut_ptr().cast(),
        )
    };
    check(status, "could not list audio devices")?;
    devices.truncate(bytes as usize / size_of::<AudioDeviceID>());
    Ok(devices)
}

#[cfg(target_os = "macos")]
fn has_streams(device: AudioDeviceID, input: bool) -> bool {
    let scope = scoped(input);
    let Ok(size) =
        object_property_size(device, K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION, scope)
    else {
        return false;
    };
    if size < size_of::<u32>() as u32 {
        return false;
    }
    let mut bytes = vec![0; size as usize];
    let address = address(K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION, scope);
    let mut returned = size;
    // SAFETY: `bytes` has `size` bytes, the size this property reported.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            &raw const address,
            0,
            ptr::null(),
            &raw mut returned,
            bytes.as_mut_ptr().cast(),
        )
    };
    if status != 0 || returned < 4 {
        return false;
    }
    u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) > 0
}

#[cfg(target_os = "macos")]
fn device_name(device: AudioDeviceID, input: bool) -> Result<String> {
    let scope = scoped(input);
    let size = object_property_size(device, K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME, scope)?;
    let mut bytes = vec![0; size as usize];
    let address = address(K_AUDIO_DEVICE_PROPERTY_DEVICE_NAME, scope);
    let mut returned = size;
    // SAFETY: `bytes` has room for the property's reported size.
    let status = unsafe {
        AudioObjectGetPropertyData(
            device,
            &raw const address,
            0,
            ptr::null(),
            &raw mut returned,
            bytes.as_mut_ptr().cast(),
        )
    };
    check(status, "could not read an audio device's name")?;
    bytes.truncate(returned as usize);
    while bytes.last() == Some(&0) {
        bytes.pop();
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

#[cfg(target_os = "macos")]
fn resolve_device(id: Option<&str>, input: bool) -> Result<Option<AudioDeviceID>> {
    let Some(id) = id.filter(|id| !id.is_empty()) else {
        return Ok(None);
    };
    let name = id.strip_prefix(NAMED).unwrap_or(id);
    if name == "default" || name.starts_with("default (") || name.starts_with("default: ") {
        return Ok(None);
    }
    if let Ok(device) = name.parse::<AudioDeviceID>() {
        return has_streams(device, input)
            .then_some(Some(device))
            .context("device not found");
    }
    device_ids()?
        .into_iter()
        .filter(|device| has_streams(*device, input))
        .find(|device| device_name(*device, input).is_ok_and(|found| found == name))
        .map(Some)
        .context("device not found")
}

/// macOS puts Core Audio's own rendering threads at real-time priority; the
/// calling thread only copies into or out of their queues.
#[allow(dead_code)]
pub fn raise_priority(_: super::Priority) -> Result<&'static str, String> {
    Err("macOS manages Core Audio thread priority".to_owned())
}

struct Unit {
    raw: AudioUnit,
}

impl Unit {
    fn new(subtype: u32) -> Result<Self> {
        let description = AudioComponentDescription {
            component_type: K_AUDIO_UNIT_TYPE_OUTPUT,
            component_subtype: subtype,
            component_manufacturer: K_AUDIO_UNIT_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        // SAFETY: the description outlives the call.
        let component = unsafe { AudioComponentFindNext(ptr::null_mut(), &raw const description) };
        ensure!(
            !component.is_null(),
            "Core Audio's HAL output unit is unavailable"
        );
        let mut raw = ptr::null_mut();
        // SAFETY: `raw` is valid for the instance the call writes.
        check(
            unsafe { AudioComponentInstanceNew(component, &raw mut raw) },
            "could not open Core Audio's output unit",
        )?;
        ensure!(!raw.is_null(), "Core Audio returned no output unit");
        Ok(Self { raw })
    }

    fn set_property<T>(&self, property: u32, scope: u32, element: u32, value: &T) -> Result<()> {
        // SAFETY: `value` is readable for its size through the call.
        check(
            unsafe {
                AudioUnitSetProperty(
                    self.raw,
                    property,
                    scope,
                    element,
                    (value as *const T).cast(),
                    size_of::<T>() as u32,
                )
            },
            "could not configure the audio unit",
        )
    }

    fn property<T>(&self, property: u32, scope: u32, element: u32) -> Result<T> {
        let mut value = std::mem::MaybeUninit::<T>::uninit();
        let mut size = size_of::<T>() as u32;
        // SAFETY: `value` is valid for `size` bytes and initialized on success.
        check(
            unsafe {
                AudioUnitGetProperty(
                    self.raw,
                    property,
                    scope,
                    element,
                    value.as_mut_ptr().cast(),
                    &raw mut size,
                )
            },
            "could not read the audio unit",
        )?;
        ensure!(
            size as usize == size_of::<T>(),
            "an audio unit property changed size"
        );
        // SAFETY: the successful property read initialized all of `value`.
        Ok(unsafe { value.assume_init() })
    }

    fn initialize(&self) -> Result<()> {
        // SAFETY: the unit was created and not yet disposed.
        check(
            unsafe { AudioUnitInitialize(self.raw) },
            "could not initialize the audio unit",
        )
    }

    fn start(&self) -> Result<()> {
        // SAFETY: the unit is initialized.
        check(
            unsafe { AudioOutputUnitStart(self.raw) },
            "could not start the audio device",
        )
    }

    fn stop(&self) {
        // SAFETY: stopping a unit that is already stopped is harmless.
        let _ = unsafe { AudioOutputUnitStop(self.raw) };
    }
}

impl Drop for Unit {
    fn drop(&mut self) {
        // SAFETY: the unit is disposed once, after its callbacks stop.
        unsafe {
            let _ = AudioOutputUnitStop(self.raw);
            let _ = AudioUnitUninitialize(self.raw);
            let _ = AudioComponentInstanceDispose(self.raw);
        }
    }
}

// SAFETY: a unit is configured before it is shared with its audio thread, and
// the owning stream stops it before its callback state can be dropped.
unsafe impl Send for Unit {}

fn stream_format_at(format: Format, rate: f64) -> AudioStreamBasicDescription {
    let sample_bytes = if format.float { 4 } else { 2 };
    let frame_bytes = format.frame_bytes() as u32;
    AudioStreamBasicDescription {
        sample_rate: rate,
        format_id: K_AUDIO_FORMAT_LINEAR_PCM,
        format_flags: K_AUDIO_FORMAT_FLAG_IS_PACKED
            | if format.float {
                K_AUDIO_FORMAT_FLAG_IS_FLOAT
            } else {
                K_AUDIO_FORMAT_FLAG_IS_SIGNED_INTEGER
            },
        bytes_per_packet: frame_bytes,
        frames_per_packet: 1,
        bytes_per_frame: frame_bytes,
        channels_per_frame: u32::from(format.channels),
        bits_per_channel: sample_bytes * 8,
        reserved: 0,
    }
}

fn stream_format(format: Format) -> AudioStreamBasicDescription {
    stream_format_at(format, f64::from(format.rate))
}

fn bytes_at_rate(format: Format, rate: f64, duration: Duration) -> usize {
    (rate.max(1.0) * duration.as_secs_f64()) as usize * format.frame_bytes()
}

#[cfg(target_os = "macos")]
fn sample_rate(device: AudioDeviceID, input: bool, fallback: u32) -> f64 {
    let actual = device_f64(device, K_AUDIO_DEVICE_PROPERTY_ACTUAL_SAMPLE_RATE, input);
    let nominal = device_f64(device, K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE, input);
    for rate in [nominal, actual] {
        if (1_000.0..=768_000.0).contains(&rate) {
            return rate;
        }
    }
    f64::from(fallback)
}

struct PendingInput {
    data: Vec<u8>,
    packets: u32,
    channels: u32,
}

#[derive(Default)]
struct FillState {
    in_use: Option<PendingInput>,
    queued: VecDeque<PendingInput>,
    end_of_stream: bool,
}

extern "C" fn supply_converter_input(
    _converter: AudioConverterRef,
    packets: *mut u32,
    data: *mut AudioBufferList,
    packet_descriptions: *mut *mut c_void,
    user_data: *mut c_void,
) -> OSStatus {
    if packets.is_null() || data.is_null() || user_data.is_null() {
        return PARAM_ERR;
    }
    // SAFETY: the converter owns no thread of its own; this runs inside
    // AudioConverterFillComplexBuffer on the thread using `Converter`, whose
    // boxed state `user_data` points to.
    unsafe {
        let state = &mut *(user_data as *mut FillState);
        state.in_use = None;
        *packets = 0;
        if (*data).number_buffers != 1 {
            return PARAM_ERR;
        }
        let Some(next) = state.queued.pop_front() else {
            (*data).buffers[0].data_byte_size = 0;
            (*data).buffers[0].data = ptr::null_mut();
            return if state.end_of_stream {
                0
            } else {
                NEED_MORE_INPUT
            };
        };
        (*data).buffers[0] = AudioBuffer {
            number_channels: next.channels,
            data_byte_size: next.data.len() as u32,
            data: next.data.as_ptr() as *mut c_void,
        };
        *packets = next.packets;
        if !packet_descriptions.is_null() {
            *packet_descriptions = ptr::null_mut();
        }
        state.in_use = Some(next);
    }
    0
}

struct Converter {
    raw: AudioConverterRef,
    fill: Box<FillState>,
    input_rate: f64,
    output_rate: f64,
    input_frame_bytes: usize,
    output_frame_bytes: usize,
    channels: u32,
}

impl Converter {
    fn new(
        input: AudioStreamBasicDescription,
        output: AudioStreamBasicDescription,
    ) -> Result<Self> {
        let mut raw = ptr::null_mut();
        // SAFETY: both descriptions outlive the call, and `raw` is valid for
        // the converter it writes.
        check(
            unsafe { AudioConverterNew(&raw const input, &raw const output, &raw mut raw) },
            "could not open Core Audio's sample-rate converter",
        )?;
        ensure!(
            !raw.is_null(),
            "Core Audio returned no sample-rate converter"
        );
        Ok(Self {
            raw,
            fill: Box::new(FillState::default()),
            input_rate: input.sample_rate,
            output_rate: output.sample_rate,
            input_frame_bytes: input.bytes_per_frame as usize,
            output_frame_bytes: output.bytes_per_frame as usize,
            channels: input.channels_per_frame,
        })
    }

    fn convert(&mut self, bytes: &[u8]) -> Result<Vec<u8>> {
        self.queue(bytes);
        self.fill_loop()
    }

    fn finish(&mut self) -> Result<Vec<u8>> {
        self.fill.end_of_stream = true;
        let output = self.fill_loop();
        self.fill.end_of_stream = false;
        self.reset()?;
        output
    }

    fn reset(&mut self) -> Result<()> {
        // SAFETY: the converter is alive, and conversion is synchronous.
        let reset = unsafe { AudioConverterReset(self.raw) };
        self.fill.end_of_stream = false;
        self.fill.queued.clear();
        check(reset, "could not reset Core Audio's sample-rate converter")
    }

    fn queue(&mut self, bytes: &[u8]) {
        let whole = bytes.len() / self.input_frame_bytes * self.input_frame_bytes;
        for part in bytes[..whole].chunks(1 << 20) {
            self.fill.queued.push_back(PendingInput {
                data: part.to_vec(),
                packets: (part.len() / self.input_frame_bytes) as u32,
                channels: self.channels,
            });
        }
    }

    fn output_capacity(&self) -> u32 {
        let input_frames: u32 = self.fill.queued.iter().map(|input| input.packets).sum();
        let frames = input_frames as f64 * self.output_rate / self.input_rate + 1024.0;
        (frames as u32).clamp(256, 8192)
    }

    fn fill_loop(&mut self) -> Result<Vec<u8>> {
        let mut converted = Vec::new();
        for _ in 0..32 {
            let capacity = self.output_capacity();
            let (bytes, packets) = self.fill_once(capacity)?;
            converted.extend_from_slice(&bytes);
            if packets < capacity || packets == 0 {
                break;
            }
        }
        Ok(converted)
    }

    fn fill_once(&mut self, capacity: u32) -> Result<(Vec<u8>, u32)> {
        let byte_capacity = capacity as usize * self.output_frame_bytes;
        let mut bytes = vec![0; byte_capacity];
        let mut output = AudioBufferList {
            number_buffers: 1,
            buffers: [AudioBuffer {
                number_channels: self.channels,
                data_byte_size: byte_capacity as u32,
                data: bytes.as_mut_ptr().cast(),
            }],
        };
        let mut packets = capacity;
        // SAFETY: the output list and bytes live through the synchronous
        // conversion. `fill` is boxed, so its address is stable, and outlives
        // the converter.
        let status = unsafe {
            AudioConverterFillComplexBuffer(
                self.raw,
                supply_converter_input,
                (&mut *self.fill) as *mut FillState as *mut c_void,
                &raw mut packets,
                &raw mut output,
                ptr::null_mut(),
            )
        };
        if status != NEED_MORE_INPUT {
            check(status, "could not convert the sound's sample rate")?;
        }
        let written = (output.buffers[0].data_byte_size as usize).min(byte_capacity);
        bytes.truncate(written);
        Ok((bytes, packets.min(capacity)))
    }
}

impl Drop for Converter {
    fn drop(&mut self) {
        // SAFETY: the converter is disposed once, before the input buffers it
        // may still reference in `fill` are dropped with `self.fill`.
        let _ = unsafe { AudioConverterDispose(self.raw) };
    }
}

#[cfg(target_os = "macos")]
fn device_u32(device: AudioDeviceID, selector: u32, input: bool) -> u32 {
    object_property(device, selector, scoped(input)).unwrap_or(0)
}

#[cfg(target_os = "macos")]
fn device_f64(device: AudioDeviceID, selector: u32, input: bool) -> f64 {
    object_property(device, selector, scoped(input)).unwrap_or(0.0)
}

#[cfg(target_os = "macos")]
fn hardware_latency(device: AudioDeviceID, input: bool, fallback_rate: u32) -> Duration {
    let frames = device_u32(device, K_AUDIO_DEVICE_PROPERTY_LATENCY, input)
        + device_u32(device, K_AUDIO_DEVICE_PROPERTY_SAFETY_OFFSET, input)
        + device_u32(device, K_AUDIO_DEVICE_PROPERTY_BUFFER_FRAME_SIZE, input);
    let rate = device_f64(device, K_AUDIO_DEVICE_PROPERTY_ACTUAL_SAMPLE_RATE, input)
        .max(device_f64(
            device,
            K_AUDIO_DEVICE_PROPERTY_NOMINAL_SAMPLE_RATE,
            input,
        ))
        .max(f64::from(fallback_rate));
    Duration::from_secs_f64(f64::from(frames) / rate)
}

struct OutputShared {
    ring: Mutex<Ring>,
    changed: Condvar,
    #[cfg(test)]
    callback_buffers: AtomicUsize,
}

impl OutputShared {
    fn new(capacity: usize) -> Self {
        Self {
            ring: Mutex::new(Ring::new(capacity)),
            changed: Condvar::new(),
            #[cfg(test)]
            callback_buffers: AtomicUsize::new(0),
        }
    }
}

extern "C" fn fill_output(
    refcon: *mut c_void,
    _flags: *mut u32,
    _timestamp: *const c_void,
    _bus: u32,
    _frames: u32,
    data: *mut AudioBufferList,
) -> OSStatus {
    if refcon.is_null() || data.is_null() {
        return 0;
    }
    // SAFETY: the stream owns this state until after its unit stops, and the
    // buffer list belongs to this callback call.
    unsafe {
        let shared = &*(refcon as *const OutputShared);
        let count = (*data).number_buffers as usize;
        #[cfg(test)]
        shared.callback_buffers.store(count, Ordering::Relaxed);
        let buffers = std::slice::from_raw_parts_mut((*data).buffers.as_mut_ptr(), count);
        {
            let mut ring = lock(&shared.ring);
            for buffer in buffers {
                if buffer.data.is_null() || buffer.data_byte_size == 0 {
                    continue;
                }
                let out = std::slice::from_raw_parts_mut(
                    buffer.data.cast::<u8>(),
                    buffer.data_byte_size as usize,
                );
                let copied = ring.read_some(out);
                out[copied..].fill(0);
            }
        }
        shared.changed.notify_all();
    }
    0
}

pub struct Output {
    unit: Unit,
    shared: Arc<OutputShared>,
    format: Format,
    device_rate: f64,
    converter: Option<Converter>,
    hardware_latency: Duration,
}

impl Output {
    pub fn open(
        speaker: Option<&str>,
        _name: &'static str,
        format: Format,
        queue: Option<Duration>,
    ) -> Result<Self> {
        // An output-only RemoteIO unit makes iOS renegotiate the shared
        // AVAudioSession to a playback category, which breaks a live call's
        // capture and playout; callers degrade to silence instead.
        #[cfg(target_os = "ios")]
        {
            if super::call_audio_active() {
                bail!("call audio owns the iOS audio session");
            }
        }
        #[cfg(target_os = "macos")]
        let (unit, device_rate, hardware_latency) = {
            let device = resolve_device(speaker, false)
                .context("these speakers are no longer connected")?;
            let subtype = if device.is_some() {
                K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT
            } else {
                K_AUDIO_UNIT_SUBTYPE_DEFAULT_OUTPUT
            };
            let unit = Unit::new(subtype)?;
            if let Some(device) = device {
                unit.set_property(
                    K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
                    K_AUDIO_UNIT_SCOPE_GLOBAL,
                    0,
                    &device,
                )?;
            }
            let output_device = device.or_else(|| default_device(false).ok()).unwrap_or(0);
            let device_rate = sample_rate(output_device, false, format.rate);
            let hardware_latency = hardware_latency(output_device, false, format.rate);
            (unit, device_rate, hardware_latency)
        };
        // iOS has exactly one output, which the system chooses and may move
        // to a speaker, receiver or headset as they come and go; RemoteIO
        // follows it. The hardware rate is the one the unit reports on its
        // output scope, with the stream's own rate as the fallback guess,
        // and the converter below covers any mismatch either way.
        #[cfg(target_os = "ios")]
        let (unit, device_rate, hardware_latency) = {
            let _ = speaker;
            let unit = Unit::new(K_AUDIO_UNIT_SUBTYPE_REMOTE_IO)?;
            let device_rate = unit
                .property::<AudioStreamBasicDescription>(
                    K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                    K_AUDIO_UNIT_SCOPE_OUTPUT,
                    0,
                )
                .map(|desc| desc.sample_rate)
                .ok()
                .filter(|rate| (1_000.0..=768_000.0).contains(rate))
                .unwrap_or(f64::from(format.rate));
            (unit, device_rate, IOS_TAIL_GRACE)
        };
        let bytes = bytes_at_rate(format, device_rate, queue.unwrap_or(DEFAULT_QUEUE))
            .max(format.frame_bytes());
        let shared = Arc::new(OutputShared::new(bytes));
        let device_format = stream_format_at(format, device_rate);
        unit.set_property(
            K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
            K_AUDIO_UNIT_SCOPE_INPUT,
            0,
            &device_format,
        )?;
        let converter = if (device_rate - f64::from(format.rate)).abs() < 0.001 {
            None
        } else {
            Some(Converter::new(stream_format(format), device_format)?)
        };
        let callback = RenderCallbackStruct {
            input_proc: Some(fill_output),
            input_proc_refcon: Arc::as_ptr(&shared) as *mut c_void,
        };
        unit.set_property(
            K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK,
            K_AUDIO_UNIT_SCOPE_INPUT,
            0,
            &callback,
        )?;
        unit.initialize()?;
        unit.start()?;
        Ok(Self {
            unit,
            shared,
            format,
            device_rate,
            converter,
            hardware_latency,
        })
    }

    pub fn write(&mut self, bytes: &[u8]) -> Result<()> {
        if let Some(converter) = self.converter.as_mut() {
            let converted = converter.convert(bytes)?;
            self.write_device(&converted)
        } else {
            self.write_device(bytes)
        }
    }

    fn write_device(&mut self, bytes: &[u8]) -> Result<()> {
        let mut rest = bytes;
        let mut ring = lock(&self.shared.ring);
        while !rest.is_empty() {
            if ring.len == ring.capacity() {
                let waited = self
                    .shared
                    .changed
                    .wait_timeout(ring, Duration::from_secs(2))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                ring = waited.0;
                ensure!(!waited.1.timed_out(), "the speakers stopped");
                continue;
            }
            let copied = ring.write_some(rest);
            rest = &rest[copied..];
        }
        Ok(())
    }

    pub fn drain(&mut self) -> Result<()> {
        if let Some(converter) = self.converter.as_mut() {
            let tail = converter.finish()?;
            self.write_device(&tail)?;
        }
        let (target, queued) = {
            let ring = lock(&self.shared.ring);
            (ring.written, ring.len)
        };
        if target > 0 {
            let deadline = Instant::now()
                + Duration::from_secs_f64(
                    queued as f64 / self.format.frame_bytes() as f64 / self.device_rate,
                )
                + Duration::from_secs(2);
            let mut ring = lock(&self.shared.ring);
            while ring.read_total < target {
                ensure!(Instant::now() < deadline, "the speakers stopped playing");
                let waited = self
                    .shared
                    .changed
                    .wait_timeout(ring, Duration::from_millis(100))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                ring = waited.0;
            }
        }
        if !self.hardware_latency.is_zero() {
            std::thread::sleep(self.hardware_latency);
        }
        Ok(())
    }

    pub fn flush(&mut self) {
        lock(&self.shared.ring).clear();
        if let Some(converter) = self.converter.as_mut() {
            let _ = converter.reset();
        }
        self.shared.changed.notify_all();
    }

    pub fn latency(&self) -> Duration {
        let queued = lock(&self.shared.ring).len;
        Duration::from_secs_f64(queued as f64 / self.format.frame_bytes() as f64 / self.device_rate)
            + self.hardware_latency
    }
}

impl Drop for Output {
    fn drop(&mut self) {
        self.unit.stop();
    }
}

// SAFETY: Core Audio serializes the render callback, the ring is internally
// synchronized, and `drop` stops the unit before the shared state is released.
unsafe impl Send for Output {}

#[cfg(target_os = "macos")]
struct InputShared {
    ring: Mutex<Ring>,
    changed: Condvar,
    unit: AudioUnit,
    render_data: *mut u8,
    render_layout: Layout,
    render_list: *mut AudioBufferList,
    frame_bytes: usize,
    error: AtomicI32,
}

#[cfg(target_os = "macos")]
impl InputShared {
    fn new(unit: AudioUnit, format: Format, frames: u32, capacity_bytes: usize) -> Result<Self> {
        let frame_bytes = format.frame_bytes();
        let capacity = frames as usize * frame_bytes;
        let render_layout = Layout::from_size_align(capacity, 16)
            .map_err(|error| anyhow!("bad input buffer layout: {error}"))?;
        // SAFETY: the layout is nonzero and valid; allocation failure is checked.
        // Zeroing makes even a short render initialized to read.
        let render_data = unsafe { alloc_zeroed(render_layout) };
        if render_data.is_null() {
            bail!("could not allocate the microphone buffer");
        }
        let buffer = AudioBuffer {
            number_channels: u32::from(format.channels),
            data_byte_size: capacity as u32,
            data: render_data.cast(),
        };
        let render_list = Box::into_raw(Box::new(AudioBufferList {
            number_buffers: 1,
            buffers: [buffer],
        }));
        Ok(Self {
            ring: Mutex::new(Ring::new(capacity_bytes)),
            changed: Condvar::new(),
            unit,
            render_data,
            render_layout,
            render_list,
            frame_bytes,
            error: AtomicI32::new(0),
        })
    }
}

#[cfg(target_os = "macos")]
impl Drop for InputShared {
    fn drop(&mut self) {
        // SAFETY: the input unit is stopped before this state drops, so only
        // this thread can release the buffer list and its aligned data.
        unsafe {
            drop(Box::from_raw(self.render_list));
            dealloc(self.render_data, self.render_layout);
        }
    }
}

// SAFETY: Core Audio serializes callbacks for one unit; the render buffer is
// otherwise untouched, and every byte queue access is behind the mutex.
#[cfg(target_os = "macos")]
unsafe impl Send for InputShared {}
// SAFETY: as for `Send`; the raw unit is only passed back to Core Audio.
#[cfg(target_os = "macos")]
unsafe impl Sync for InputShared {}

#[cfg(target_os = "macos")]
extern "C" fn capture_input(
    refcon: *mut c_void,
    flags: *mut u32,
    timestamp: *const c_void,
    bus: u32,
    frames: u32,
    _data: *mut AudioBufferList,
) -> OSStatus {
    if refcon.is_null() || frames == 0 {
        return 0;
    }
    // SAFETY: the stream owns this state until after its unit stops. Core
    // Audio serializes the input callback, so the render buffers have one user.
    unsafe {
        let shared = &*(refcon as *const InputShared);
        let bytes = frames as usize * shared.frame_bytes;
        if bytes > shared.render_layout.size() {
            shared.error.store(PARAM_ERR, Ordering::Relaxed);
            return PARAM_ERR;
        }
        (*shared.render_list).buffers[0].data_byte_size = bytes as u32;
        let status = AudioUnitRender(
            shared.unit,
            flags,
            timestamp,
            bus,
            frames,
            shared.render_list,
        );
        shared.error.store(status, Ordering::Relaxed);
        if status != 0 {
            return status;
        }
        let rendered = (*shared.render_list).buffers[0].data_byte_size as usize;
        let captured = rendered.min(bytes) / shared.frame_bytes * shared.frame_bytes;
        if captured > 0 {
            let captured = std::slice::from_raw_parts(shared.render_data, captured);
            lock(&shared.ring).write_overwrite(captured);
            shared.changed.notify_all();
        }
    }
    0
}

#[cfg(target_os = "macos")]
pub struct Input {
    unit: Unit,
    shared: Arc<InputShared>,
    converter: Option<Converter>,
    fragment_bytes: usize,
    converted: Vec<u8>,
    converted_at: usize,
}

#[cfg(target_os = "macos")]
impl Input {
    pub fn open(
        microphone: Option<&str>,
        _name: &'static str,
        format: Format,
        fragment: Duration,
    ) -> Result<Self> {
        let device = match resolve_device(microphone, true)
            .context("this microphone is no longer connected")?
        {
            Some(device) => device,
            None => default_device(true).context("no default microphone")?,
        };
        let unit = Unit::new(K_AUDIO_UNIT_SUBTYPE_HAL_OUTPUT)?;
        let on = 1u32;
        unit.set_property(
            K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
            K_AUDIO_UNIT_SCOPE_INPUT,
            1,
            &on,
        )?;
        let off = 0u32;
        unit.set_property(
            K_AUDIO_OUTPUT_UNIT_PROPERTY_ENABLE_IO,
            K_AUDIO_UNIT_SCOPE_OUTPUT,
            0,
            &off,
        )?;
        unit.set_property(
            K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
            K_AUDIO_UNIT_SCOPE_GLOBAL,
            0,
            &device,
        )?;
        let input_rate = sample_rate(device, true, format.rate);
        let device_format = stream_format_at(format, input_rate);
        unit.set_property(
            K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
            K_AUDIO_UNIT_SCOPE_OUTPUT,
            1,
            &device_format,
        )?;
        let converter = if (input_rate - f64::from(format.rate)).abs() < 0.001 {
            None
        } else {
            Some(Converter::new(device_format, stream_format(format))?)
        };
        let device_frames = unit
            .property::<u32>(
                K_AUDIO_DEVICE_PROPERTY_BUFFER_FRAME_SIZE,
                K_AUDIO_UNIT_SCOPE_GLOBAL,
                0,
            )
            .unwrap_or(1024);
        let frames = INPUT_CALLBACK_FRAMES.max(device_frames.saturating_mul(2));
        let capacity = bytes_at_rate(format, input_rate, (fragment * 4).max(RECORDING))
            .max(format.frame_bytes());
        let shared = Arc::new(InputShared::new(unit.raw, format, frames, capacity)?);
        let fragment_bytes = bytes_at_rate(format, input_rate, fragment).max(format.frame_bytes());
        let callback = RenderCallbackStruct {
            input_proc: Some(capture_input),
            input_proc_refcon: Arc::as_ptr(&shared) as *mut c_void,
        };
        unit.set_property(
            K_AUDIO_OUTPUT_UNIT_PROPERTY_SET_INPUT_CALLBACK,
            K_AUDIO_UNIT_SCOPE_GLOBAL,
            0,
            &callback,
        )?;
        unit.initialize()?;
        unit.start()?;
        Ok(Self {
            unit,
            shared,
            converter,
            fragment_bytes,
            converted: Vec::new(),
            converted_at: 0,
        })
    }

    pub fn read(&mut self, bytes: &mut [u8]) -> Result<()> {
        if self.converter.is_none() {
            return self.read_device(bytes);
        }
        let mut rest = bytes;
        while !rest.is_empty() {
            if self.converted_at == self.converted.len() {
                self.converted.clear();
                self.converted_at = 0;
                let mut captured = vec![0; self.fragment_bytes];
                self.read_device(&mut captured)?;
                self.converted = match self.converter.as_mut() {
                    Some(converter) => converter.convert(&captured)?,
                    None => captured,
                };
                if self.converted.is_empty() {
                    continue;
                }
            }
            let copied = rest.len().min(self.converted.len() - self.converted_at);
            rest[..copied]
                .copy_from_slice(&self.converted[self.converted_at..self.converted_at + copied]);
            self.converted_at += copied;
            rest = &mut rest[copied..];
        }
        Ok(())
    }

    fn read_device(&mut self, bytes: &mut [u8]) -> Result<()> {
        let mut rest = bytes;
        let mut ring = lock(&self.shared.ring);
        while !rest.is_empty() {
            let error = self.shared.error.load(Ordering::Relaxed);
            ensure!(
                error == 0,
                "the microphone stopped: Core Audio error {}",
                status_text(error)
            );
            if ring.len == 0 {
                let waited = self
                    .shared
                    .changed
                    .wait_timeout(ring, Duration::from_secs(2))
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                ring = waited.0;
                ensure!(!waited.1.timed_out(), "the microphone stopped");
                continue;
            }
            let copied = ring.read_some(rest);
            rest = &mut rest[copied..];
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
impl Drop for Input {
    fn drop(&mut self) {
        self.unit.stop();
    }
}

// SAFETY: as for `Output`.
#[cfg(target_os = "macos")]
unsafe impl Send for Input {}

/// Microphones belong to the voice build, which the first iOS port leaves
/// out; opening one fails until it lands.
#[cfg(target_os = "ios")]
pub struct Input;

#[cfg(target_os = "ios")]
impl Input {
    pub fn open(_: Option<&str>, _: &'static str, _: Format, _: Duration) -> Result<Self> {
        bail!("Hushroom has no microphone on iOS yet")
    }

    pub fn read(&mut self, _: &mut [u8]) -> Result<()> {
        bail!("Hushroom has no microphone on iOS yet")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_audio_structures_match_their_c_layout() {
        assert_eq!(size_of::<AudioComponentDescription>(), 20);
        assert_eq!(size_of::<AudioStreamBasicDescription>(), 40);
        assert_eq!(size_of::<AudioBuffer>(), 16);
        assert_eq!(size_of::<AudioBufferList>(), 24);
        assert_eq!(size_of::<AudioObjectPropertyAddress>(), 12);
        assert_eq!(size_of::<RenderCallbackStruct>(), 16);
    }

    #[test]
    fn the_byte_ring_wraps_and_overwrites() {
        let mut ring = Ring::new(5);
        assert_eq!(ring.write_some(b"abcd"), 4);
        let mut out = [0; 2];
        assert_eq!(ring.read_some(&mut out), 2);
        assert_eq!(&out, b"ab");
        assert_eq!(ring.write_some(b"efgh"), 3);
        ring.write_overwrite(b"123456789");
        let mut all = [0; 5];
        assert_eq!(ring.read_some(&mut all), 5);
        assert_eq!(&all, b"56789");
    }

    #[test]
    fn converters_finish_at_their_output_rate() -> Result<()> {
        fn converted_frames(
            input_rate: u32,
            output_rate: u32,
            input_frames: usize,
        ) -> Result<usize> {
            let format = Format {
                rate: input_rate,
                channels: 1,
                float: false,
            };
            let mut converter = Converter::new(
                stream_format(format),
                stream_format_at(format, f64::from(output_rate)),
            )?;
            let mut input = Vec::new();
            for frame in 0..input_frames {
                let t = frame as f64 / f64::from(input_rate);
                let sample = (t * 440.0 * std::f64::consts::TAU).sin() * 8_000.0;
                input.extend_from_slice(&(sample as i16).to_ne_bytes());
            }
            let mut output = Vec::new();
            for chunk in input.chunks(640) {
                output.extend(converter.convert(chunk)?);
            }
            output.extend(converter.finish()?);
            Ok(output.len() / 2)
        }

        for (input_rate, output_rate) in [(48_000, 16_000), (16_000, 48_000), (48_000, 44_100)] {
            let input_frames = input_rate as usize / 10;
            let expected = output_rate as usize / 10;
            let converted = converted_frames(input_rate, output_rate, input_frames)?;
            eprintln!(
                "{input_rate} to {output_rate}: {converted} frames, expected about {expected}"
            );
            assert!(
                (expected * 95 / 100..=expected * 105 / 100).contains(&converted),
                "{input_rate} to {output_rate}: expected about {expected}, got {converted}"
            );
        }
        Ok(())
    }

    /// Plays a quarter-second tone on the default speakers; run with
    /// `--ignored` where hearing it is safe.
    #[test]
    #[ignore = "plays audible sound"]
    fn output_plays_a_tone() -> Result<()> {
        let format = Format {
            rate: 48_000,
            channels: 2,
            float: false,
        };
        let mut output = Output::open(
            None,
            "Core Audio test",
            format,
            Some(Duration::from_millis(100)),
        )?;
        let mut bytes = Vec::new();
        for frame in 0..format.rate as usize / 4 {
            let t = frame as f64 / f64::from(format.rate);
            let sample = (t * 440.0 * std::f64::consts::TAU).sin() * 8_000.0;
            for _ in 0..format.channels {
                bytes.extend_from_slice(&(sample as i16).to_ne_bytes());
            }
        }
        output.write(&bytes)?;
        output.drain()?;
        assert_eq!(output.shared.callback_buffers.load(Ordering::Relaxed), 1);
        Ok(())
    }
}
