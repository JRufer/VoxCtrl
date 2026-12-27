//! NeuTTS's C API (neutts.h, v2.0.1) and the sidecar's requests on top of it.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::Path;
use std::ptr;

use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde::Deserialize;
use serde_json::{json, Value};

pub const VERSION: Option<&str> = Some("2.0.1");

/// Voices kept open at once; a server speaks with many people's.
const MAX_OPEN_VOICES: usize = 32;

#[repr(C)]
struct Options {
    n_threads: c_int,
    data_dir: *const c_char,
    neural_engine: c_int,
    telemetry: c_int,
    reserved: [c_int; 4],
}

type AudioCallback = unsafe extern "C" fn(*const f32, usize, *mut c_void) -> c_int;

extern "C" {
    fn neutts_last_error() -> *const c_char;
    fn neutts_options_default() -> Options;
    fn neutts_model_open(
        backbone: *const c_char,
        decoder: *const c_char,
        options: *const Options,
        out: *mut *mut c_void,
    ) -> c_int;
    fn neutts_model_close(model: *mut c_void);
    fn neutts_voice_open(
        model: *mut c_void,
        path: *const c_char,
        transcript: *const c_char,
        language: *const c_char,
        out: *mut *mut c_void,
    ) -> c_int;
    fn neutts_voice_close(voice: *mut c_void);
    fn neutts_voice_create_ex(
        model: *mut c_void,
        encoder: *const c_char,
        samples: *const f32,
        n_samples: usize,
        sample_rate: c_int,
        transcript: *const c_char,
        language: *const c_char,
        out_path: *const c_char,
        out_warnings: *mut u32,
    ) -> c_int;
    fn neutts_synthesize_stream(
        model: *mut c_void,
        voice: *const c_void,
        text: *const c_char,
        language: *const c_char,
        seed: u64,
        on_audio: AudioCallback,
        user: *mut c_void,
        out_audio: *mut *mut c_void,
    ) -> c_int;
    fn neutts_audio_cut_short(audio: *const c_void) -> c_int;
    fn neutts_audio_free(audio: *mut c_void);
}

#[derive(Deserialize)]
struct LoadParams {
    backbone: String,
    decoder: String,
    data_dir: String,
    #[serde(default)]
    threads: i32,
}

#[derive(Deserialize)]
struct Voice {
    path: String,
    transcript: String,
    language: String,
}

#[derive(Deserialize)]
struct SpeakParams {
    text: String,
    language: String,
    voice: Voice,
}

#[derive(Deserialize)]
struct CreateParams {
    encoder: String,
    pcm_b64: String,
    rate: i32,
    transcript: String,
    language: String,
    out: String,
}

pub struct Engine {
    model: *mut c_void,
    /// Open voices by path.
    voices: HashMap<String, *mut c_void>,
}

impl Default for Engine {
    fn default() -> Self {
        Self { model: ptr::null_mut(), voices: HashMap::new() }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.close();
    }
}

fn check(status: c_int) -> Result<(), String> {
    if status == 0 {
        return Ok(());
    }
    // SAFETY: NeuTTS returns NULL or a string that lives until its next call.
    let message = unsafe {
        let p = neutts_last_error();
        if p.is_null() {
            String::new()
        } else {
            CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    };
    Err(if message.is_empty() { format!("NeuTTS failed ({status})") } else { message })
}

fn c(text: &str) -> Result<CString, String> {
    CString::new(text).map_err(|_| "text holds a NUL character".to_string())
}

fn params<T: for<'de> Deserialize<'de>>(params: Value) -> Result<T, String> {
    serde_json::from_value(params).map_err(|e| format!("invalid params: {e}"))
}

fn samples(pcm_b64: &str) -> Result<Vec<f32>, String> {
    let bytes = STANDARD.decode(pcm_b64).map_err(|e| format!("pcm_b64: {e}"))?;
    Ok(bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
}

unsafe extern "C" fn on_audio(samples: *const f32, n: usize, user: *mut c_void) -> c_int {
    // SAFETY: `user` is the closure `speak` passes for the length of the call,
    // and NeuTTS hands over `n` samples valid for this callback.
    let (emit, pcm) = unsafe {
        let emit = &mut *user.cast::<&mut dyn FnMut(Value) -> bool>();
        (emit, if n == 0 { &[][..] } else { std::slice::from_raw_parts(samples, n) })
    };
    let bytes: Vec<u8> = pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).collect();
    c_int::from(emit(json!({ "pcm_b64": STANDARD.encode(bytes) })))
}

impl Engine {
    pub fn call(&mut self, method: &str, p: Value, emit: &mut dyn FnMut(Value) -> bool) -> Result<Value, String> {
        match method {
            "load" => self.load(params(p)?),
            "speak" => self.speak(params(p)?, emit),
            "create_voice" => self.create_voice(params(p)?),
            other => Err(format!("unknown method: {other}")),
        }
    }

    fn close_voices(&mut self) {
        for (_, voice) in self.voices.drain() {
            // SAFETY: opened by `voice` and closed once, before its model.
            unsafe { neutts_voice_close(voice) };
        }
    }

    fn close(&mut self) {
        self.close_voices();
        if !self.model.is_null() {
            // SAFETY: opened by `load`; its voices are closed.
            unsafe { neutts_model_close(self.model) };
            self.model = ptr::null_mut();
        }
    }

    fn load(&mut self, p: LoadParams) -> Result<Value, String> {
        self.close();
        crate::unpack::unpack(Path::new(&p.data_dir))
            .map_err(|e| format!("write NeuTTS's files to {}: {e}", p.data_dir))?;
        let data_dir = c(&format!("{}/data", p.data_dir))?;
        let (backbone, decoder) = (c(&p.backbone)?, c(&p.decoder)?);
        // SAFETY: the strings outlive the call; `Options` matches neutts.h.
        unsafe {
            let mut options = neutts_options_default();
            options.n_threads = p.threads;
            options.data_dir = data_dir.as_ptr();
            options.telemetry = 0;
            check(neutts_model_open(backbone.as_ptr(), decoder.as_ptr(), &options, &mut self.model))?;
        }
        Ok(json!({}))
    }

    fn loaded(&self) -> Result<*mut c_void, String> {
        (!self.model.is_null()).then_some(self.model).ok_or_else(|| "the model is not loaded".into())
    }

    fn voice(&mut self, v: &Voice) -> Result<*mut c_void, String> {
        if let Some(open) = self.voices.get(&v.path) {
            return Ok(*open);
        }
        if self.voices.len() >= MAX_OPEN_VOICES {
            self.close_voices();
        }
        let model = self.loaded()?;
        let (path, transcript, language) = (c(&v.path)?, c(&v.transcript)?, c(&v.language)?);
        let mut voice = ptr::null_mut();
        // SAFETY: the strings outlive the call and the model is open.
        check(unsafe { neutts_voice_open(model, path.as_ptr(), transcript.as_ptr(), language.as_ptr(), &mut voice) })?;
        self.voices.insert(v.path.clone(), voice);
        Ok(voice)
    }

    fn speak(&mut self, p: SpeakParams, mut emit: &mut dyn FnMut(Value) -> bool) -> Result<Value, String> {
        let model = self.loaded()?;
        let voice = self.voice(&p.voice)?;
        let (text, language) = (c(&p.text)?, c(&p.language)?);
        let mut audio = ptr::null_mut();
        // SAFETY: model and voice are open, and `emit` outlives the call that
        // hands it to `on_audio` on this thread.
        let status = unsafe {
            neutts_synthesize_stream(
                model,
                voice,
                text.as_ptr(),
                language.as_ptr(),
                0,
                on_audio,
                ptr::from_mut(&mut emit).cast(),
                &mut audio,
            )
        };
        let mut cut_short = false;
        if !audio.is_null() {
            // SAFETY: made by the call above and freed once.
            unsafe {
                cut_short = neutts_audio_cut_short(audio) != 0;
                neutts_audio_free(audio);
            }
        }
        check(status)?;
        Ok(json!({ "cut_short": cut_short }))
    }

    fn create_voice(&mut self, p: CreateParams) -> Result<Value, String> {
        let model = self.loaded()?;
        let pcm = samples(&p.pcm_b64)?;
        let part = format!("{}.part{}", p.out, std::process::id());
        let (encoder, transcript) = (c(&p.encoder)?, c(&p.transcript)?);
        let (language, out) = (c(&p.language)?, c(&part)?);
        let mut warnings = 0u32;
        // SAFETY: the strings and samples outlive the call.
        let made = check(unsafe {
            neutts_voice_create_ex(
                model,
                encoder.as_ptr(),
                pcm.as_ptr(),
                pcm.len(),
                p.rate,
                transcript.as_ptr(),
                language.as_ptr(),
                out.as_ptr(),
                &mut warnings,
            )
        })
        .and_then(|()| std::fs::rename(&part, &p.out).map_err(|e| format!("save the voice: {e}")));
        if let Err(e) = made {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
        if let Some(old) = self.voices.remove(&p.out) {
            // SAFETY: opened by `voice`; no request is using it.
            unsafe { neutts_voice_close(old) };
        }
        Ok(json!({ "warnings": warnings }))
    }
}
