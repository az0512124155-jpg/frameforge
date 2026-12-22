"""Runs inside Blender (local or Colab): blender -b --factory-startup --python render.py -- job.json"""
import json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import bpy
import guard

job = json.load(open(sys.argv[sys.argv.index("--") + 1], encoding="utf-8"))
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
if scene.world is None:
    scene.world = bpy.data.worlds.new("World")
W, H, FPS, FRAMES = job["width"], job["height"], job["fps"], job["frames"]
r = scene.render
r.resolution_x, r.resolution_y, r.fps, r.fps_base = W, H, FPS, 1
scene.frame_start, scene.frame_end = 1, FRAMES
scene.view_settings.view_transform = "AgX"
scene.view_settings.look = "AgX - Medium High Contrast"

ns = {"__name__": "scene"}
exec(guard.check(open(job["scene"], encoding="utf-8").read(), "scene.py"), ns)
ns["build"](scene, W, H, FPS, FRAMES)
if scene.camera is None:
    raise RuntimeError("build() must set scene.camera")

# Everything below belongs to the app, whatever the scene script set.
r.resolution_x, r.resolution_y, r.fps, r.fps_base = W, H, FPS, 1
r.resolution_percentage = job["percent"]
scene.frame_start, scene.frame_end = 1, FRAMES
r.engine = "CYCLES"
r.use_persistent_data = True
r.film_transparent = False
r.image_settings.media_type = "IMAGE"
r.image_settings.file_format = "PNG"
r.image_settings.color_mode = "RGB"
prefs = bpy.context.preferences.addons["cycles"].preferences
device = "CPU"
for kind in ("OPTIX", "CUDA"):
    try:
        prefs.compute_device_type = kind
    except TypeError:
        continue
    prefs.get_devices()
    gpus = [d for d in prefs.devices if d.type == kind]
    if gpus:
        for d in prefs.devices:
            d.use = d.type == kind
        device = kind
        break
c = scene.cycles
c.device = "CPU" if device == "CPU" else "GPU"
c.samples, c.use_adaptive_sampling, c.adaptive_threshold = job["samples"], True, 0.03
c.use_denoising = True
c.denoiser = "OPTIX" if device == "OPTIX" else "OPENIMAGEDENOISE"
c.max_bounces, c.transmission_bounces, c.transparent_max_bounces = 10, 10, 10
c.caustics_reflective = c.caustics_refractive = False
print(f"FF device {device}", flush=True)

frames = job["only"] or range(1, FRAMES + 1)
os.makedirs(job["out"], exist_ok=True)
for i, f in enumerate(frames, 1):
    path = os.path.join(job["out"], f"{f:05d}.png")
    if not os.path.exists(path):
        scene.frame_set(f)
        r.filepath = path + ".part.png"
        t = time.time()
        bpy.ops.render.render(write_still=True)
        os.replace(path + ".part.png", path)
        print(f"FF took {time.time() - t:.1f}", flush=True)
    print(f"FF frame {i} {len(frames)}", flush=True)
