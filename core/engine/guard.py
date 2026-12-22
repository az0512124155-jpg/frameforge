"""Checks model-written Python before it runs.

This is a guard rail, not a sandbox: it blocks the ordinary ways to reach files,
processes and the network, and it runs on every generated script.
"""
import ast

IMPORTS = {"bpy", "bmesh", "mathutils", "math", "random", "numpy", "colorsys", "itertools", "functools", "collections"}
NAMES = {"open", "exec", "eval", "compile", "__import__", "globals", "locals", "vars", "getattr", "setattr",
         "delattr", "input", "breakpoint", "__builtins__", "__loader__", "__spec__"}
# Attributes that reach the disk, the shell or Blender's own script runner.
ATTRS = {"wm", "script", "handlers", "timers", "utils", "driver_namespace", "app", "libraries", "texts", "text",
         "fromfile", "tofile", "load", "save", "savez", "savez_compressed", "loadtxt", "savetxt", "genfromtxt",
         "memmap", "open_memmap", "ctypeslib", "f2py", "lib", "DataSource", "save_render", "filepath",
         "filepath_raw", "as_module", "driver_add", "sys", "os", "subprocess", "testing", "distutils"}


def check(source, name):
    tree = ast.parse(source, name)
    for node in ast.walk(tree):
        bad = None
        if isinstance(node, ast.Import):
            bad = next((a.name for a in node.names if a.name not in IMPORTS and a.name != "mathutils.noise"), None)
        elif isinstance(node, ast.ImportFrom):
            root = (node.module or "").split(".")[0]
            if node.level or root not in IMPORTS:
                bad = node.module or "relative import"
            else:
                bad = next((a.name for a in node.names if a.name in ATTRS | NAMES or a.name == "*"), None)
        elif isinstance(node, ast.Name) and node.id in NAMES:
            bad = node.id
        elif isinstance(node, ast.Attribute) and (node.attr in ATTRS or node.attr.startswith("__")):
            bad = "." + node.attr
        if bad:
            raise PermissionError(f"{name}:{node.lineno}: '{bad}' is not allowed in generated code")
    return compile(tree, name, "exec")


if __name__ == "__main__":
    check("import bpy, math\nfrom mathutils import Vector\nbpy.data.objects.new('a', None)\n", "ok")
    for evil in ("import os", "from os import path", "open('x')", "bpy.ops.wm.quit_blender()", "().__class__",
                 "import numpy as np\nnp.fromfile('x')", "getattr(1,'x')", "from bpy import app",
                 "import numpy.ctypeslib", "from numpy import *"):
        try:
            check(evil, "evil")
        except PermissionError:
            continue
        raise SystemExit(f"guard let through: {evil!r}")
    print("guard ok")
