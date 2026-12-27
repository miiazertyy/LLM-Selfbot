# Call Bot

Joins a Discord call through the real Discord app on Windows, listens, and talks back. It uses a second account that is
logged in on Discord, and two virtual audio devices: one it hears the call on, one it talks into. No token.

It is being moved into LLMSelfbot. Until then it is an app of its own.

- **Get it:** the `CallBot-windows-x64` artifact of the newest [Call Bot run](../.github/workflows/callbot.yml).
- **Build it:** put `sherpa-onnx-v1.13.8-win-x64-static-MT-Release-lib.tar.bz2`, from sherpa-onnx's v1.13.8 release, in
  `build-libs/`, then `build.bat build --release`.
- **Test it:** `build.bat test --lib`. What is in `examples/` needs two virtual audio devices nobody is listening to, named
  in `CALLBOT_EARS` and `CALLBOT_MOUTH`. The workflow runs them on GitHub, with stand-ins for Discord and OpenCode.
- **Icon:** Discord's logo, which is a trademark of Discord Inc. For a build that gets published, set `CALLBOT_ICON=face`
  while building: it uses the bot's own face.

## What it needs

- **Two virtual audio cables.** [VB-CABLE](https://vb-audio.com/Cable/) and Hi-Fi Cable, on the same page, are free. Steam's
  two streaming devices and Voicemeeter work too. It finds them by itself, and says which one to pick in Discord.
- **[OpenCode](https://opencode.ai)** (`npm i -g @opencode/cli`), for the AI models.

The first time, the Call page shows a list that ticks itself as things start working.

## Making it yours

- **Voices:** change the pitch, add an effect, mix two natural voices, or open a voice file: a Supertonic voice (`.json`),
  or a Piper one (`.onnx` with its `.onnx.json`, French or English). Dropping the file on the window works too.
- **Personality:** keep your own ways to act next to the app's, and save or open one as a file.
- **Words:** how it says a word, and words it never says.
- **The whole setup** goes in one file, in Setup. Not in it: devices, people, calls, the AI's account, and Piper voices.

A Piper voice is tried by a second copy of the app first, so a broken file can't take the app down.

## Picking up calls

Off until you turn it on in Setup. The rules have the names LLM-Selfbot already uses: `answer`, `quiet_hours`, `per_day`,
`ring_seconds`, `max_minutes`. It presses the button in Discord's window, so that window has to be open.

## In `speech/`

| Files | From | Licence |
| --- | --- | --- |
| `phondata`, `phonindex`, `phontab`, `intonations`, `*_dict`, `lang/` | [eSpeak NG](https://github.com/espeak-ng/espeak-ng), how French and English words are pronounced | GPL-3.0 |
| `vad.onnx` | [Silero VAD](https://github.com/snakers4/silero-vad), tells speech from other sound | MIT |

## Downloaded the first time

None of these are in this repository. The About page lists them too.

| What | Licence |
| --- | --- |
| [Parakeet TDT 0.6b v3](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v3), hears what people say, by NVIDIA | CC BY 4.0 |
| [Supertonic 3](https://huggingface.co/Supertone/supertonic-3), the natural voices, by Supertone | OpenRAIL-M: free to use and share, with a list of things it can't be used for |
| [3D-Speaker CAM++](https://github.com/modelscope/3D-Speaker), knows who is talking | Apache 2.0 |
| Light voices from [Piper](https://huggingface.co/rhasspy/piper-voices): Siwis | CC BY 4.0 |
| Jessica and Pierre (UPMC) | CC BY-SA 4.0 |
| Tom | AGPL 3 |
| Gilles | CC0 |
| Kristin and Norman | public domain |

Left out because their licence does not allow it: Piper's HFC Female, HFC Male and Ryan (non-commercial), Alan (all rights
reserved), and every voice fine-tuned from Lessac (research only), the older copies of Siwis, UPMC and Jenny included.
