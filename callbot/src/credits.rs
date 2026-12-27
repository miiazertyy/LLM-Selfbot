//! What this app is made of, for the About page. Name, what it does here, who made it, licence, where to find it.
pub struct Credit { pub name: &'static str, pub does: &'static str, pub by: &'static str, pub licence: &'static str, pub url: &'static str }
const fn c(name: &'static str, does: &'static str, by: &'static str, licence: &'static str, url: &'static str) -> Credit { Credit { name, does, by, licence, url } }

pub const HOME: &str = "https://github.com/miiazertyy/LLM-Selfbot";
pub const CREDITS: [Credit; 17] = [
    c("Parakeet TDT 0.6b v3", "hears what people say", "NVIDIA", "CC BY 4.0", "https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3"),
    c("Supertonic 3", "the natural voices", "Supertone", "OpenRAIL-M, with rules on what it can be used for", "https://huggingface.co/Supertone/supertonic-3"),
    c("Silero VAD", "tells voices from other sounds", "Silero Team", "MIT", "https://github.com/snakers4/silero-vad"),
    c("3D-Speaker CAM++", "knows who's talking", "Alibaba", "Apache 2.0", "https://github.com/modelscope/3D-Speaker"),
    c("Siwis", "light French voice", "Piper, SIWIS data by the University of Edinburgh", "CC BY 4.0", "https://datashare.is.ed.ac.uk/handle/10283/2353"),
    c("Jessica and Pierre", "light French voices", "Piper, UPMC data by MaryTTS", "CC BY-SA 4.0", "https://github.com/marytts/upmc-pierre-data"),
    c("Tom", "light French voice", "Tjiho", "AGPL 3", "https://git.bksp.space/Tjiho/French-tts-model-piper"),
    c("Gilles", "light French voice", "Piper, read by Gilles G. Le Blanc for LibriVox", "CC0", "https://www.kaggle.com/datasets/bryanpark/french-single-speaker-speech-dataset"),
    c("Kristin", "light English voice", "Bryce Beattie, from LibriVox", "public domain", "https://brycebeattie.com/files/tts/"),
    c("Norman", "light English voice", "Bryce Beattie, from LibriVox", "public domain", "https://brycebeattie.com/files/tts/"),
    c("eSpeak NG", "how French and English words sound", "its contributors", "GPL 3", "https://github.com/espeak-ng/espeak-ng"),
    c("sherpa-onnx", "runs all of the above", "the k2-fsa project", "Apache 2.0", "https://github.com/k2-fsa/sherpa-onnx"),
    c("ONNX Runtime", "under sherpa-onnx", "Microsoft", "MIT", "https://github.com/microsoft/onnxruntime"),
    c("OpenCode", "talks to the AI models", "Anomaly", "MIT", "https://github.com/anomalyco/opencode"),
    c("egui", "this window", "Emil Ernerfeldt", "MIT or Apache 2.0", "https://github.com/emilk/egui"),
    c("cpal", "sound in and out", "the RustAudio project", "Apache 2.0", "https://github.com/RustAudio/cpal"),
    c("Simple Icons", "the shape of Discord's logo, a trademark of Discord Inc.", "its contributors", "CC0", "https://simpleicons.org"),
];

/// What this build is: its version, and the commit it was made from when GitHub made it.
pub fn version() -> String { match option_env!("GITHUB_SHA") { Some(s) if s.len() > 7 => format!("{} ({})", env!("CARGO_PKG_VERSION"), &s[..7]), _ => env!("CARGO_PKG_VERSION").into() } }

#[cfg(test)]
mod tests {
    use crate::settings::{SUPER, VOICES};
    #[test]
    fn every_voice_is_credited() { for v in VOICES.iter().filter(|v| v.file != SUPER) { assert!(super::CREDITS.iter().any(|c| c.name.contains(&*v.name)), "{}", v.name) } }
}
