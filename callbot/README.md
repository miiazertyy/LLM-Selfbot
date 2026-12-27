# Call Bot

Joins a Discord call through the real Discord app on Windows, listens, and talks back. It uses a second account that is
logged in on Discord, and two virtual audio devices: one it hears the call on, one it talks into. No token.

It is being moved into LLMSelfbot. Until then it is an app of its own.

- **Get it:** the `CallBot-windows-x64` artifact of the newest [Call Bot run](../.github/workflows/callbot.yml).
- **Build it:** put `sherpa-onnx-v1.13.8-win-x64-static-MT-Release-lib.tar.bz2`, from sherpa-onnx's v1.13.8 release, in
  `build-libs/`, then `build.bat build --release`.
- **Test it:** `build.bat test --lib`. What is in `examples/` needs a PC with virtual audio devices.

## In `speech/`

| Files | From | Licence |
| --- | --- | --- |
| `phondata`, `phonindex`, `phontab`, `intonations`, `*_dict`, `lang/` | [eSpeak NG](https://github.com/espeak-ng/espeak-ng), how French and English words are pronounced | GPL-3.0 |
| `vad.onnx` | [Silero VAD](https://github.com/snakers4/silero-vad), tells speech from other sound | MIT |
