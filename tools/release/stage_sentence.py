"""Lay out the sentence model package for `pack-data --sentence DIR`.

    python tools/release/stage_sentence.py [--llama-bin DIR] [--model FILE] [--crt DIR] [--out DIR]

Defaults: the M0 bench download (spikes/bench/dl/llama-vulkan/bin and
model/Qwen3-0.6B-Q8_0.gguf), the newest Visual Studio 2022 x64 CRT redist folder,
target/sentence-stage. Only what llama.dll needs is copied: llama.dll, ggml*.dll
(the Vulkan backend and every CPU variant: ggml picks one at run time), libomp.dll,
the C++ runtime, and the licenses. Doc: docs/APP.md "Engine data".
"""
import argparse
import glob
import os
import shutil
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
DL = os.path.join(ROOT, "spikes", "bench", "dl")
CRT_FILES = ["msvcp140.dll", "vcruntime140.dll", "vcruntime140_1.dll"]


def newest_crt():
    pattern = r"C:\Program Files*\Microsoft Visual Studio\2022\*\VC\Redist\MSVC\*\x64\Microsoft.VC143.CRT"
    found = sorted(glob.glob(pattern), key=lambda p: [int(x) if x.isdigit() else x for x in p.split(os.sep)[-3].split(".")])
    return found[-1] if found else None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--llama-bin", default=os.path.join(DL, "llama-vulkan", "bin"))
    ap.add_argument("--model", default=os.path.join(DL, "model", "Qwen3-0.6B-Q8_0.gguf"))
    ap.add_argument("--crt", default=newest_crt())
    ap.add_argument("--out", default=os.path.join(ROOT, "target", "sentence-stage"))
    a = ap.parse_args()
    if not a.crt:
        sys.exit("no Visual Studio 2022 CRT redist folder found: pass --crt")
    files = ["llama.dll", "libomp.dll", "LICENSE-LLVM-OpenMP"]
    files += sorted(os.path.basename(p) for p in glob.glob(os.path.join(a.llama_bin, "ggml*.dll")) if "rpc" not in os.path.basename(p))
    shutil.rmtree(a.out, ignore_errors=True)
    os.makedirs(a.out)
    for f in files:
        shutil.copy2(os.path.join(a.llama_bin, f), a.out)
    for f in CRT_FILES:
        shutil.copy2(os.path.join(a.crt, f), a.out)
    shutil.copy2(a.model, a.out)
    for p in glob.glob(os.path.join(ROOT, "data", "licenses-sentence", "*")):
        shutil.copy2(p, a.out)
    total = sum(os.path.getsize(os.path.join(a.out, f)) for f in os.listdir(a.out))
    print(f"{len(os.listdir(a.out))} files, {total / 1048576:.1f} MB -> {a.out}")


if __name__ == "__main__":
    main()
