# Interoperability corpus

The fixed drawing files the reading tests open: one per family of each format. They are inputs, not
outputs — no test writes into this directory.

Every file is owned by this repository, is licensed under the repository's Apache-2.0 license, and
contains no vendor sample drawing: each one was produced by us, from the description below.

## DXF

The DXF files carry one drawing: the layer `INTEROP`, a line from `(0, 0)` to `(120.5, 40.25)`, a
circle of radius `12.5` at `(60, 20)`, and the text `INTEROP` 2.5 units high, in millimeters
(`$INSUNITS` = 4). The author wrote them from the published DXF reference for this repository.

| File | `$ACADVER` | Handles | Notes |
|---|---|---|---|
| `r12.dxf` | `AC1009` | none, as R12 has none | the writer of this repository refuses a target before R2000, so this file is written by hand |
| `r2000.dxf` | `AC1015` | `$HANDSEED` = `1F`, entities `11`, `12`, `13` | written by hand |
| `r2004.dxf`, `r2007.dxf`, `r2010.dxf`, `r2013.dxf`, `r2018.dxf` | `AC1018`, `AC1021`, `AC1024`, `AC1027`, `AC1032` | as `r2000.dxf` | `r2000.dxf` with the version value changed; the drawing is identical |

## DWG

The DWG files carry the fixed sample drawing of `arc_io_dwg::testing` in `arc-core`: the layer
`WALLS`, a line on it in model space, the block `DOOR` holding one circle of radius 1, and one
insert of `DOOR`, in millimeters; the header holds the fingerprint
`{5F1C0A2E-7B3D-4C8A-9E61-2D4F0B7A9C13}`. The library `arc-io-dwg` wraps wrote each file at the
version named by its name, in the same in-memory build, so the three files differ only in the
layout the version requires. There is no DWG writer in this repository yet: these are the only
families the reader can be given today, and they are the three the milestone names.

## Checksums

```
19d3455531bd13e5d14a513ba591f38c6c064b4f310cbfe9286dbe591051c578  r12.dxf
db9b38f2be02d12c2dab0f724105ea9682a5406dbac41273fadfe3d60dd0f97c  r2000.dxf
d971d0601065f9b0895a51d99048377752821df13f0d0963642b830719a4802e  r2004.dxf
35c4a6d948450a7983226060800b93b2472d88e8017f6a6c74d18362e9251e0d  r2007.dxf
7ed949e34a97c7a4abf598592546f1380900e19913ac5a4fdd0c413cc2fbccd9  r2010.dxf
9f672c8a2b48d2cb02b6895910980fe56aa4d295a6bee8b61a5d1c79967c6a9b  r2013.dxf
b2c93332bb0a04fd8403cca6228f5ae9a8e01e992137b8014d57ea5da17bc5c4  r2018.dxf
8051b58e48a5b3b9f38608ba214921f62924faff266866582193c2a4943cac4d  r2010.dwg
80faae8157f9a80281d0da10e6179a38686ebdb8357ef53a0194b281cb72fc8e  r2013.dwg
986d43aa0eb7f5d9b3242351d01bf5e1b2d4cf227a4820ce9419729c91ef47d7  r2018.dwg
```

The suite corpus repositories named in `docs/architecture/dwg-compatibility.md` do not exist yet;
these files stand in until they do, and are kept small enough to stay in the repository.
