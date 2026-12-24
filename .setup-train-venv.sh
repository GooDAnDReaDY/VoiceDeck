#!/usr/bin/env bash
# CPU training environment for the English cleanup model smoke run.
set -euo pipefail
VENV=/home/vadim/vd-train-venv
python3 -m venv "$VENV"
"$VENV/bin/pip" install --upgrade pip
"$VENV/bin/pip" install --index-url https://download.pytorch.org/whl/cpu torch
"$VENV/bin/pip" install transformers onnx onnxruntime
"$VENV/bin/python" -c "import torch, transformers, onnx, onnxruntime; print('torch', torch.__version__, 'transformers', transformers.__version__)"
echo VENV_DONE
