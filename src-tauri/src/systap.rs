//! The other side of the call: a Core Audio *global* process tap, which hears
//! every app's sound on every output device (macOS 14.2+).
//!
//! An earlier version tapped only the default output device, which goes deaf
//! when Meet or Zoom plays to another device, or when headphones are switched
//! mid-call. The global tap follows the audio, not the device. The private
//! aggregate device that hosts it is clocked by the current output device;
//! `recorder.rs` rebuilds the tap if that device changes.

use std::ffi::{c_void, CStr};
use std::ptr::NonNull;
use std::sync::mpsc::Sender;
use std::sync::Arc;

use anyhow::{anyhow, Result};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::AnyThread;
use objc2_core_audio::{
    kAudioAggregateDeviceIsPrivateKey, kAudioAggregateDeviceMainSubDeviceKey, kAudioAggregateDeviceNameKey,
    kAudioAggregateDeviceSubDeviceListKey, kAudioAggregateDeviceTapAutoStartKey, kAudioAggregateDeviceTapListKey,
    kAudioAggregateDeviceUIDKey, kAudioDevicePropertyDeviceUID, kAudioDevicePropertyNominalSampleRate, kAudioHardwarePropertyDefaultOutputDevice,
    kAudioHardwarePropertyProcessObjectList, kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectSystemObject, kAudioProcessPropertyIsRunningOutput, kAudioProcessPropertyPID, kAudioSubDeviceUIDKey,
    kAudioSubTapDriftCompensationKey, kAudioSubTapUIDKey, kAudioTapPropertyFormat, AudioDeviceCreateIOProcID,
    AudioDeviceDestroyIOProcID, AudioDeviceIOProcID, AudioDeviceStart, AudioDeviceStop, AudioHardwareCreateAggregateDevice,
    AudioHardwareCreateProcessTap, AudioHardwareDestroyAggregateDevice, AudioHardwareDestroyProcessTap,
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress, CATapDescription, CATapMuteBehavior,
};
use objc2_core_audio_types::{AudioBufferList, AudioStreamBasicDescription, AudioTimeStamp};
use objc2_core_foundation::CFDictionary;
use objc2_foundation::{NSArray, NSMutableDictionary, NSNumber, NSString};

use crate::audio::{Levels, Msg, Track};

fn address(selector: u32) -> AudioObjectPropertyAddress {
    AudioObjectPropertyAddress { mSelector: selector, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain }
}

fn check(status: i32, what: &str) -> Result<()> {
    if status == 0 {
        Ok(())
    } else {
        Err(anyhow!("{what} failed (Core Audio error {status})"))
    }
}

fn get<T: Copy>(object: AudioObjectID, selector: u32, empty: T) -> Result<T> {
    let mut value = empty;
    let mut size = std::mem::size_of::<T>() as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(object, NonNull::from(&address(selector)), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::from(&mut value).cast())
    };
    check(status, "Reading an audio property")?;
    Ok(value)
}

fn get_list(object: AudioObjectID, selector: u32) -> Vec<AudioObjectID> {
    let mut ids = vec![0 as AudioObjectID; 512];
    let mut size = (ids.len() * std::mem::size_of::<AudioObjectID>()) as u32;
    let status = unsafe {
        AudioObjectGetPropertyData(object, NonNull::from(&address(selector)), 0, std::ptr::null(), NonNull::from(&mut size), NonNull::new(ids.as_mut_ptr().cast()).unwrap())
    };
    if status != 0 {
        return Vec::new();
    }
    ids.truncate(size as usize / std::mem::size_of::<AudioObjectID>());
    ids
}

/// The current default output device; the aggregate device takes its clock from it.
pub fn default_output() -> Option<AudioObjectID> {
    get(kAudioObjectSystemObject as AudioObjectID, kAudioHardwarePropertyDefaultOutputDevice, 0u32).ok().filter(|id| *id != 0)
}

fn device_uid(device: AudioObjectID) -> Result<Retained<NSString>> {
    let raw: *mut c_void = get(device, kAudioDevicePropertyDeviceUID, std::ptr::null_mut())?;
    unsafe { Retained::from_raw(raw as *mut NSString) }.ok_or_else(|| anyhow!("Output device has no UID"))
}

/// True when any other app is sending sound to an output right now: if so and
/// the tap still hears pure silence, something is wrong.
pub fn others_playing() -> bool {
    let me = std::process::id() as i32;
    get_list(kAudioObjectSystemObject as AudioObjectID, kAudioHardwarePropertyProcessObjectList).into_iter().any(|process| {
        let running: u32 = get(process, kAudioProcessPropertyIsRunningOutput, 0u32).unwrap_or(0);
        let pid: i32 = get(process, kAudioProcessPropertyPID, -1i32).unwrap_or(-1);
        running != 0 && pid != me
    })
}

struct Context {
    tx: Sender<Msg>,
    levels: Arc<Levels>,
}

unsafe extern "C-unwind" fn io_proc(
    _device: AudioObjectID,
    _now: NonNull<AudioTimeStamp>,
    input: NonNull<AudioBufferList>,
    _input_time: NonNull<AudioTimeStamp>,
    _output: NonNull<AudioBufferList>,
    _output_time: NonNull<AudioTimeStamp>,
    client: *mut c_void,
) -> i32 {
    let context = &*(client as *const Context);
    let list = input.as_ref();
    let count = list.mNumberBuffers as usize;
    if count == 0 {
        return 0;
    }
    let buffers = std::slice::from_raw_parts(list.mBuffers.as_ptr(), count);
    let mut mono: Vec<f32> = Vec::new();
    if count == 1 {
        // Interleaved: one buffer, N channels per frame.
        let b = &buffers[0];
        let channels = b.mNumberChannels.max(1) as usize;
        if b.mData.is_null() {
            return 0;
        }
        let samples = std::slice::from_raw_parts(b.mData as *const f32, b.mDataByteSize as usize / 4);
        mono.reserve(samples.len() / channels);
        for frame in samples.chunks(channels) {
            mono.push(frame.iter().sum::<f32>() / frame.len() as f32);
        }
    } else {
        // Non-interleaved: one buffer per channel.
        let frames = buffers[0].mDataByteSize as usize / 4;
        mono.resize(frames, 0.0);
        for b in buffers {
            if b.mData.is_null() {
                continue;
            }
            let samples = std::slice::from_raw_parts(b.mData as *const f32, (b.mDataByteSize as usize / 4).min(frames));
            for (m, s) in mono.iter_mut().zip(samples) {
                *m += s / count as f32;
            }
        }
    }
    let peak = mono.iter().fold(0f32, |p, s| p.max(s.abs()));
    context.levels.bump(Track::System, peak);
    context.levels.count_system(mono.len());
    let _ = context.tx.send(Msg::Samples(mono));
    0
}

pub struct SystemTap {
    tap: AudioObjectID,
    aggregate: AudioObjectID,
    proc_id: AudioDeviceIOProcID,
    context: *mut Context,
    pub sample_rate: u32,
    pub clock_device: AudioObjectID,
}

// The raw pointers are only touched on start and drop; Core Audio owns the callback thread.
unsafe impl Send for SystemTap {}

fn dict() -> Retained<NSMutableDictionary<NSString, AnyObject>> {
    NSMutableDictionary::new()
}

fn key(k: &CStr) -> Retained<NSString> {
    NSString::from_str(k.to_str().unwrap_or_default())
}

fn insert(d: &NSMutableDictionary<NSString, AnyObject>, k: &CStr, v: &AnyObject) {
    unsafe { d.setObject_forKey(v, objc2::runtime::ProtocolObject::from_ref(&*key(k))) };
}

impl SystemTap {
    pub fn start(tx: Sender<Msg>, levels: Arc<Levels>) -> Result<Self> {
        let output = default_output().ok_or_else(|| anyhow!("No sound output device"))?;
        let output_uid = device_uid(output)?;

        // 1. A global tap: every process, every device, nothing excluded, nothing muted.
        let description = unsafe { CATapDescription::initStereoGlobalTapButExcludeProcesses(CATapDescription::alloc(), &NSArray::<NSNumber>::new()) };
        unsafe {
            description.setMuteBehavior(CATapMuteBehavior::Unmuted);
            description.setPrivate(true);
            description.setName(&NSString::from_str("Fono call audio"));
        }
        let mut tap: AudioObjectID = 0;
        check(unsafe { AudioHardwareCreateProcessTap(Some(&description), &mut tap) }, "Creating the system audio tap")?;
        let tap_uid = unsafe { description.UUID().UUIDString() };

        let format: AudioStreamBasicDescription = match get(
            tap,
            kAudioTapPropertyFormat,
            AudioStreamBasicDescription { mSampleRate: 0.0, mFormatID: 0, mFormatFlags: 0, mBytesPerPacket: 0, mFramesPerPacket: 0, mBytesPerFrame: 0, mChannelsPerFrame: 0, mBitsPerChannel: 0, mReserved: 0 },
        ) {
            Ok(f) => f,
            Err(e) => {
                unsafe { AudioHardwareDestroyProcessTap(tap) };
                return Err(e);
            }
        };
        let sample_rate = if format.mSampleRate > 0.0 { format.mSampleRate as u32 } else { 48_000 };

        // 2. A private aggregate device hosting the tap, clocked by the current output device.
        let tap_entry = dict();
        insert(&tap_entry, kAudioSubTapUIDKey, &tap_uid);
        insert(&tap_entry, kAudioSubTapDriftCompensationKey, &NSNumber::new_bool(true));
        let sub_entry = dict();
        insert(&sub_entry, kAudioSubDeviceUIDKey, &output_uid);

        let properties = dict();
        let unique = format!("dev.pstepanov.fono.tap.{}.{}", std::process::id(), tap);
        insert(&properties, kAudioAggregateDeviceUIDKey, &NSString::from_str(&unique));
        insert(&properties, kAudioAggregateDeviceNameKey, &NSString::from_str("Fono call audio"));
        insert(&properties, kAudioAggregateDeviceMainSubDeviceKey, &output_uid);
        insert(&properties, kAudioAggregateDeviceIsPrivateKey, &NSNumber::new_bool(true));
        insert(&properties, kAudioAggregateDeviceTapAutoStartKey, &NSNumber::new_bool(true));
        insert(&properties, kAudioAggregateDeviceSubDeviceListKey, &NSArray::from_retained_slice(&[sub_entry]));
        insert(&properties, kAudioAggregateDeviceTapListKey, &NSArray::from_retained_slice(&[tap_entry]));

        let cf: &CFDictionary = unsafe { &*(Retained::as_ptr(&properties) as *const CFDictionary) };
        let mut aggregate: AudioObjectID = 0;
        if let Err(e) = check(unsafe { AudioHardwareCreateAggregateDevice(cf, NonNull::from(&mut aggregate)) }, "Creating the capture device") {
            unsafe { AudioHardwareDestroyProcessTap(tap) };
            return Err(e);
        }

        // The rate the audio really arrives at is the aggregate's clock, i.e. the output device's:
        // AirPods in a call run at 16 or 24 kHz, not the 48 kHz the tap's own format claims. Reading
        // the tap's format here once squeezed the other side of two calls into half the time.
        let sample_rate = match get(aggregate, kAudioDevicePropertyNominalSampleRate, 0f64) {
            Ok(rate) if rate >= 8_000.0 => rate.round() as u32,
            _ => sample_rate,
        };

        // 3. The callback, then start.
        let context = Box::into_raw(Box::new(Context { tx, levels }));
        let mut proc_id: AudioDeviceIOProcID = None;
        let created = check(
            unsafe { AudioDeviceCreateIOProcID(aggregate, Some(io_proc), context as *mut c_void, NonNull::from(&mut proc_id)) },
            "Attaching to the capture device",
        );
        let started = created.and_then(|_| check(unsafe { AudioDeviceStart(aggregate, proc_id) }, "Starting system audio capture"));
        if let Err(e) = started {
            unsafe {
                if proc_id.is_some() {
                    AudioDeviceDestroyIOProcID(aggregate, proc_id);
                }
                AudioHardwareDestroyAggregateDevice(aggregate);
                AudioHardwareDestroyProcessTap(tap);
                drop(Box::from_raw(context));
            }
            return Err(e);
        }

        Ok(Self { tap, aggregate, proc_id, context, sample_rate, clock_device: output })
    }
}

impl Drop for SystemTap {
    fn drop(&mut self) {
        unsafe {
            AudioDeviceStop(self.aggregate, self.proc_id);
            AudioDeviceDestroyIOProcID(self.aggregate, self.proc_id);
            AudioHardwareDestroyAggregateDevice(self.aggregate);
            AudioHardwareDestroyProcessTap(self.tap);
            // The callback can no longer run once the IOProc is destroyed.
            drop(Box::from_raw(self.context));
        }
    }
}
