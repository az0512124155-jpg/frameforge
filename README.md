# FrameForge

אפליקציית Windows ליצירת סרטוני מוצר קולנועיים בתלת-ממד. מודלי שפה מתכננים, כותבים סצנת Blender וסאונד בקוד, בודקים את הפריימים ומוציאים MP4. אין שימוש במודל ליצירת וידאו.

A Windows app that makes cinematic 3D product films. Language models plan the film, write the Blender scene and the soundtrack as code, review the frames and deliver an MP4. No video generation model is involved.

**Status: early preview (0.1).** One film type so far: product films.

## How it works

1. You describe the product, optionally with a reference video or image, and answer multiple-choice questions.
2. A background agent (OpenCode) does the research; Claude and GPT plan, alone or together.
3. Blender renders low-resolution previews, a model reviews them, and the scene is corrected.
4. The film renders on Google Colab, or on your own GPU when Colab is not available.

## Requirements

Windows 11, [Blender 5.1](https://www.blender.org/), FFmpeg, and [Claude Code](https://claude.com/claude-code) and/or Codex CLI signed in with your own account. Optional: OpenCode for research, [uv](https://docs.astral.sh/uv/) for Colab.

## Safety

Models write Python that runs in Blender on your computer. `core/engine/guard.py` allows only modelling and maths modules and blocks file, process and network access. It is a guard rail, not a sandbox.

## Build

```
npm install
npx tauri icon app-icon.svg
npx tauri build
```

MIT license. Colab access uses Google's [colab-mcp](https://github.com/googlecolab/colab-mcp) (Apache-2.0), downloaded at run time.
