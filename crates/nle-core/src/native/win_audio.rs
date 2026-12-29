#![allow(unsafe_code)]
//! Windows `waveOut` real audio output backend, isolated in one FFI module.
//!
//! A pool of prepared `WAVEHDR` buffers is kept queued on the default output device
//! (`WAVE_MAPPER`). [`WinAudioOutput::played_frames`] reads the device's own sample position via
//! `waveOutGetPosition(TIME_SAMPLES)` so the shared [`crate::playback::AudioClock`] follows the
//! hardware clock rather than a wall-clock timer.

use crate::audio::{AudioError, AudioOutput};
use windows::Win32::Media::Audio::{
    CALLBACK_NULL, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WAVEOUTCAPSW,
    waveOutClose, waveOutGetDevCapsW, waveOutGetNumDevs, waveOutGetPosition, waveOutOpen,
    waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader, waveOutWrite,
};
use windows::Win32::Media::{MMTIME, TIME_SAMPLES};
use windows::core::PSTR;

/// Number of queued device buffers (6 x 10 ms = ~60 ms of device latency).
const BUFFER_COUNT: usize = 6;

struct Slot {
    header: Box<WAVEHDR>,
    data: Vec<u8>,
    in_use: bool,
}

/// Safe wrapper over an open `HWAVEOUT` output stream with a small prepared-buffer ring.
pub struct WinAudioOutput {
    handle: HWAVEOUT,
    slots: Vec<Slot>,
    device_name: String,
    sample_rate: u32,
    channels: u16,
    bytes_per_frame: usize,
    max_frames_per_slot: usize,
    next_slot: usize,
    last_raw: u32,
    wrap_offset: u64,
}

impl std::fmt::Debug for WinAudioOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WinAudioOutput")
            .field("device_name", &self.device_name)
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

// SAFETY: with `CALLBACK_NULL` the waveOut handle is only used by whichever single thread owns this
// value; it is moved from the UI thread to the playback worker once, never shared between threads.
unsafe impl Send for WinAudioOutput {}

impl WinAudioOutput {
    /// Opens the default waveOut device as 16-bit PCM at `sample_rate` / `channels`.
    pub fn open(sample_rate: u32, channels: u16) -> Result<Self, AudioError> {
        if sample_rate == 0 || sample_rate > 192_000 {
            return Err(AudioError::Unsupported(format!(
                "sample rate {sample_rate} Hz is not supported by the waveOut backend"
            )));
        }
        if channels == 0 || channels > 8 {
            return Err(AudioError::Unsupported(format!(
                "{channels} audio channels are not supported by the waveOut backend"
            )));
        }
        let num_devs = unsafe { waveOutGetNumDevs() };
        if num_devs == 0 {
            return Err(AudioError::Unsupported(
                "no audio output device is present (waveOutGetNumDevs == 0)".to_owned(),
            ));
        }
        let bytes_per_frame = usize::from(channels) * 2;
        let block_align = u16::try_from(bytes_per_frame)
            .map_err(|_| AudioError::Unsupported("invalid channel count".to_owned()))?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: channels,
            nSamplesPerSec: sample_rate,
            nAvgBytesPerSec: sample_rate.saturating_mul(u32::from(block_align)),
            nBlockAlign: block_align,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        let mut handle = HWAVEOUT(std::ptr::null_mut());
        let code = unsafe {
            waveOutOpen(
                Some(&mut handle),
                WAVE_MAPPER,
                &format,
                None,
                None,
                CALLBACK_NULL,
            )
        };
        if code != 0 || handle.is_invalid() {
            return Err(AudioError::Io(format!(
                "waveOutOpen failed with MMRESULT {code}"
            )));
        }

        let mut caps = WAVEOUTCAPSW::default();
        let caps_size = u32::try_from(std::mem::size_of::<WAVEOUTCAPSW>()).unwrap_or(0);
        let device_name =
            if unsafe { waveOutGetDevCapsW(WAVE_MAPPER as usize, &mut caps, caps_size) } == 0 {
                // `WAVEOUTCAPSW` is packed: copy the name array out before borrowing it.
                let pname = caps.szPname;
                let end = pname.iter().position(|&c| c == 0).unwrap_or(pname.len());
                let name = String::from_utf16_lossy(&pname[..end]).trim().to_owned();
                if name.is_empty() {
                    "Default audio output".to_owned()
                } else {
                    name
                }
            } else {
                "Default audio output".to_owned()
            };

        let max_frames_per_slot = (sample_rate as usize / 100).max(64);
        let slot_bytes = max_frames_per_slot * bytes_per_frame;
        let mut slots = Vec::with_capacity(BUFFER_COUNT);
        for _ in 0..BUFFER_COUNT {
            let mut data = vec![0_u8; slot_bytes];
            let mut header = Box::new(WAVEHDR {
                lpData: PSTR(data.as_mut_ptr()),
                dwBufferLength: slot_bytes as u32,
                dwBytesRecorded: 0,
                dwUser: 0,
                dwFlags: 0,
                dwLoops: 0,
                lpNext: std::ptr::null_mut(),
                reserved: 0,
            });
            let prep = unsafe {
                waveOutPrepareHeader(
                    handle,
                    header.as_mut(),
                    u32::try_from(std::mem::size_of::<WAVEHDR>()).unwrap_or(0),
                )
            };
            if prep != 0 {
                // The header was not prepared; just close the device.
                unsafe {
                    let _ = waveOutClose(handle);
                }
                return Err(AudioError::Io(format!(
                    "waveOutPrepareHeader failed with MMRESULT {prep}"
                )));
            }
            slots.push(Slot {
                header,
                data,
                in_use: false,
            });
        }

        Ok(Self {
            handle,
            slots,
            device_name,
            sample_rate,
            channels,
            bytes_per_frame,
            max_frames_per_slot,
            next_slot: 0,
            last_raw: 0,
            wrap_offset: 0,
        })
    }

    fn slot_is_free(slot: &Slot) -> bool {
        let flags = slot.header.dwFlags;
        !slot.in_use || (flags & windows::Win32::Media::Audio::WHDR_DONE) != 0
    }
}

impl Drop for WinAudioOutput {
    fn drop(&mut self) {
        unsafe {
            let _ = waveOutReset(self.handle);
            let hdr_size = u32::try_from(std::mem::size_of::<WAVEHDR>()).unwrap_or(0);
            for slot in &mut self.slots {
                let _ = waveOutUnprepareHeader(self.handle, slot.header.as_mut(), hdr_size);
            }
            let _ = waveOutClose(self.handle);
        }
    }
}

impl AudioOutput for WinAudioOutput {
    fn write_pcm(&mut self, interleaved_f32: &[f32]) -> Result<usize, AudioError> {
        let frames_capacity = interleaved_f32.len() / self.bytes_per_frame;
        if frames_capacity == 0 {
            return Ok(0);
        }
        // Find a free slot first so we only convert as many frames as we can submit.
        let Some(idx) = (0..self.slots.len())
            .map(|offset| (self.next_slot + offset) % self.slots.len())
            .find(|&i| Self::slot_is_free(&self.slots[i]))
        else {
            return Ok(0);
        };
        let frames = frames_capacity.min(self.max_frames_per_slot);
        let n_bytes = frames * self.bytes_per_frame;
        let slot = &mut self.slots[idx];
        for (frame_idx, chunk) in interleaved_f32[..frames * self.bytes_per_frame]
            .chunks_exact(self.bytes_per_frame)
            .enumerate()
        {
            let dst = frame_idx * self.bytes_per_frame;
            for (ch_idx, sample) in chunk.iter().enumerate() {
                let scaled = (sample.clamp(-1.0, 1.0) * 32_767.0).round() as i16;
                let bytes = scaled.to_le_bytes();
                slot.data[dst + ch_idx * 2] = bytes[0];
                slot.data[dst + ch_idx * 2 + 1] = bytes[1];
            }
        }
        slot.header.dwBufferLength = n_bytes as u32;
        slot.header.dwFlags &= !windows::Win32::Media::Audio::WHDR_DONE;
        let header_ptr: *mut WAVEHDR = slot.header.as_mut();
        let code = unsafe {
            waveOutWrite(
                self.handle,
                header_ptr,
                u32::try_from(std::mem::size_of::<WAVEHDR>()).unwrap_or(0),
            )
        };
        if code != 0 {
            return Err(AudioError::Io(format!(
                "waveOutWrite failed with MMRESULT {code}"
            )));
        }
        slot.in_use = true;
        self.next_slot = (idx + 1) % self.slots.len();
        Ok(frames)
    }

    fn max_chunk_frames(&self) -> usize {
        self.max_frames_per_slot
    }

    fn available_frames(&self) -> usize {
        self.slots.iter().filter(|s| Self::slot_is_free(s)).count() * self.max_frames_per_slot
    }

    fn played_frames(&mut self) -> u64 {
        let mut mmt = MMTIME {
            wType: TIME_SAMPLES,
            ..MMTIME::default()
        };
        let size = u32::try_from(std::mem::size_of::<MMTIME>()).unwrap_or(0);
        let code = unsafe { waveOutGetPosition(self.handle, &mut mmt, size) };
        if code != 0 {
            return self.wrap_offset + u64::from(self.last_raw);
        }
        // SAFETY: `u.sample` is the active union member for TIME_SAMPLES.
        let raw = unsafe { mmt.u.sample };
        if raw < self.last_raw {
            self.wrap_offset = self.wrap_offset.saturating_add(1_u64 << 32);
        }
        self.last_raw = raw;
        self.wrap_offset + u64::from(raw)
    }

    fn device_name(&self) -> &str {
        &self.device_name
    }

    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }
}

/// Number of waveOut output devices visible to this process (0 on headless machines).
#[must_use]
pub fn output_device_count() -> u32 {
    unsafe { waveOutGetNumDevs() }
}
