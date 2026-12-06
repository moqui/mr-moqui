# Shared by the fixture generators of crates/moqui-ml (plans/Machine-Learning.md §4: fixtures made once, outside the
# test run, with the reference environment target/ml-ref/venv). The arrays of an area are written one after another as
# little-endian f32 to <area>/data.bin, and each one's shape and offset (in f32s) to <area>/manifest.json, with the
# area's other values; the Rust tests read them (src/testdata.rs).
# CC0 1.0 Universal (see LICENSE.md).
import json
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
TESTDATA = os.path.dirname(HERE)


class Fixture:
    def __init__(self, area):
        self.dir = os.path.join(TESTDATA, area)
        os.makedirs(self.dir, exist_ok=True)
        self.manifest = {}
        self.data = []
        self.offset = 0

    def array(self, name, value):
        a = np.asarray(value, dtype=np.float32)
        self.manifest[name] = {"shape": list(a.shape), "offset": self.offset}
        self.data.append(a.reshape(-1))
        self.offset += a.size
        return a

    def value(self, name, value):
        self.manifest[name] = value

    def save(self):
        np.concatenate(self.data).astype("<f4").tofile(os.path.join(self.dir, "data.bin"))
        with open(os.path.join(self.dir, "manifest.json"), "w") as f:
            json.dump(self.manifest, f, indent=1, sort_keys=True)
            f.write("\n")
        size = os.path.getsize(os.path.join(self.dir, "data.bin"))
        print(f"{self.dir}: {len(self.manifest)} entries, {size} bytes of data", file=sys.stderr)
