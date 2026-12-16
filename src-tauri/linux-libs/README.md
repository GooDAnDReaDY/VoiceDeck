# Linux runtime libraries

This directory is staged at release time by `scripts/prepare-linux-gpu.sh`:

- `libtranscribe.so.0.6`
- `libggml.so.1`
- `libggml-base.so.1`
- `libggml-cpu-*.so`

They are bundled as Tauri resources under `/usr/lib/VoiceDeck/linux-libs/`.
The generated shared libraries are ignored by Git; only this file is tracked.
The GPU backend module (`libggml-vulkan.so`) is installed separately from the
Components tab into the user's runtime directory.
