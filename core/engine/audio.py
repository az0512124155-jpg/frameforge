"""Runs the generated soundtrack inside Blender's Python (it ships numpy)."""
import json, os, sys, wave
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import numpy as np
import guard

job = json.load(open(sys.argv[sys.argv.index("--") + 1], encoding="utf-8"))
SR, dur = 48000, job["duration"]
ns = {"__name__": "soundtrack"}
exec(guard.check(open(job["audio"], encoding="utf-8").read(), "audio.py"), ns)
x = np.asarray(ns["make"](SR, dur, job["plan"]), dtype=np.float64)
if x.ndim == 1:
    x = np.stack([x, x], 1)
if x.ndim != 2 or x.shape[1] != 2:
    raise ValueError(f"make() must return shape (samples, 2), got {x.shape}")
if not np.isfinite(x).all():
    raise ValueError("make() returned NaN or infinity")
n = int(SR * dur)
x = x[:n] if len(x) >= n else np.pad(x, ((0, n - len(x)), (0, 0)))
peak = np.abs(x).max()
if peak < 1e-4:
    raise ValueError("make() returned silence")
x = x / peak * 0.9
f = int(SR * 0.02)
x[:f] *= np.linspace(0, 1, f)[:, None]
x[-f:] *= np.linspace(1, 0, f)[:, None]
with wave.open(job["out"], "wb") as w:
    w.setnchannels(2); w.setsampwidth(2); w.setframerate(SR)
    w.writeframes((x * 32767).astype("<i2").tobytes())
print("FF audio ok", flush=True)
