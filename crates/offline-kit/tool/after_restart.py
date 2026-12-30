"""Makes a snapshot of the TEST TARGET look as if Windows had been restarted since: the system DLLs in it move to other
addresses, and the exe's pointers to them follow. Only for testing the replay host; edits the snapshot in place.

usage: python -I tool/after_restart.py SNAPSHOT_FOLDER
"""
import struct
import sys

folder = sys.argv[1]
text = open(folder + "/snapshot.txt", encoding="utf-8").read().split("\n")
exe = [l for l in text if l.startswith("exe ")][0].split(" ")
assert exe[4].lower() == "dummy.exe", "only for the test target"
exe_base, exe_size = int(exe[1], 16), int(exe[2], 16)
SHIFT = -0x40_0000_0000

moved = []
for i, l in enumerate(text):
    p = l.split(" ")
    if p[0] == "m" and int(p[1], 16) != exe_base:
        base, size = int(p[1], 16), int(p[2], 16)
        moved.append((base, base + size))
        text[i] = f"m {base + SHIFT:x} {p[2]} {' '.join(p[3:])}"
inside = lambda a: any(b <= a < e for b, e in moved)

regions, changed = [], 0
with open(folder + "/memory.bin", "r+b") as f:
    for l in text:
        if not l.startswith("r "):
            continue
        p = l.split(" ")
        at, size, file = int(p[1], 16), int(p[2], 16), int(p[6], 16)
        if exe_base <= at < exe_base + exe_size and p[5] in "SL":
            f.seek(file)
            data = bytearray(f.read(size))
            for o in range(0, size - 7, 8):
                v = struct.unpack_from("<Q", data, o)[0]
                if inside(v):
                    struct.pack_into("<Q", data, o, v + SHIFT)
                    changed += 1
            f.seek(file)
            f.write(data)
        if inside(at):
            p[1] = f"{at + SHIFT:x}"
        regions.append(" ".join(p))
regions.sort(key=lambda r: int(r.split(" ")[1], 16))
rest = [l for l in text if not l.startswith("r ") and l not in ("end", "")]
open(folder + "/snapshot.txt", "w", encoding="utf-8", newline="\n").write("\n".join(rest + regions + ["end", ""]))
print(f"{len(moved)} DLLs moved, {changed} pointers changed")
