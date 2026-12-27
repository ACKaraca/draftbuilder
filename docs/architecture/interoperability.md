# DraftBuilder interoperability

This document lists every format DraftBuilder reads or writes with its direction and fidelity level,
the mapping principles, how exchange is validated, how losses are reported and which formats are
deliberately unsupported. Fidelity levels follow the suite policy: **view** (geometry and appearance),
**data** (semantics, properties, relationships) and **edit** (native editing with full behavior).
All levels below are targets; each is verified as described under Validation before it is stated as
supported in release notes.

## Formats

### Drawings

| Format | Read | Write | Phase | Notes |
|---|---|---|---|---|
| DWG | edit | edit (phase 2) | 1 read, 2 write | Native format; version targets in [dwg-compatibility.md](dwg-compatibility.md) ([DB-INTEROP-001](../product/capabilities/19-interoperability-standards.md), [DB-INTEROP-002](../product/capabilities/19-interoperability-standards.md)) |
| DXF (ASCII and binary) | edit | edit | 1 | Native format, implemented from the published DXF reference ([DB-INTEROP-003](../product/capabilities/19-interoperability-standards.md)) |
| DWT template | edit | edit | 1 | A DWG used as a template ([DB-AUTO-008](../product/capabilities/18-customization-automation.md)) |
| DWS standards file | data | data | 2 | A DWG holding standard layers and styles ([DB-INTEROP-024](../product/capabilities/19-interoperability-standards.md)) |
| DGN V7 | view and data (read); view (underlay) | — | 3 underlay, 5 read | From its published specification ([DB-INTEROP-033](../product/capabilities/19-interoperability-standards.md), [DB-XREF-028](../product/capabilities/12-references-underlays.md)) |
| Later DGN versions | view | view | 3 | Subject to a published specification ([OQ-04](../product/open-questions.md)) |
| `.draftb` sidecar package | edit | edit | 1 | Journal history, recovery journal, settings, Hub metadata; a documented SQLite schema |
| Other Arc documents | view | — | 3 | Attached as references through the Arc document package ([DB-XREF-029](../product/capabilities/12-references-underlays.md)) |
| Arc exchange package | data | data | 5 | Written and read by connectors inside other applications ([DB-INTEROP-035](../product/capabilities/19-interoperability-standards.md)); specified in `arc-core` |

### Sheets, images and documents

| Format | Read | Write | Phase | Notes |
|---|---|---|---|---|
| PDF | view (underlay), data (import to geometry) | view, with layers, hyperlinks, bookmarks | 1 write, 2 read | [DB-PLOT-032](../product/capabilities/14-layouts-plotting.md), [DB-XREF-023](../product/capabilities/12-references-underlays.md), [DB-XREF-027](../product/capabilities/12-references-underlays.md) |
| SVG | — | view | 1 | [DB-PLOT-033](../product/capabilities/14-layouts-plotting.md) |
| PNG, JPEG, TIFF, BMP | view (images) | view (plot and export) | 1 | Raster images and raster plotting |
| GeoTIFF and world files | view, placed by georeference | — | 3 | [DB-REAL-018](../product/capabilities/16-point-clouds-geolocation.md) |
| DWF, DWFx | view | view | 3 | Subject to a published specification ([OQ-05](../product/open-questions.md)) |
| CTB, STB plot style tables | edit | edit | 1 | [DB-PLOT-024](../product/capabilities/14-layouts-plotting.md) |
| Plotter configuration files | data (imported settings) | — | 2 | [DB-PLOT-023](../product/capabilities/14-layouts-plotting.md) |
| DSD sheet lists | data | data | 2 | [DB-PLOT-036](../product/capabilities/14-layouts-plotting.md) |
| Sheet sets (`.arcsheets`) | edit | edit | 2 | [Sheet set format](sheet-set-format.md), [ADR-0009](../adr/0009-documented-text-format-for-sheet-sets.md) |

### Content and configuration

| Format | Read | Write | Phase | Notes |
|---|---|---|---|---|
| LIN linetype libraries | edit | edit | 1 | [DB-LAYER-029](../product/capabilities/07-layers-properties.md) |
| PAT hatch pattern libraries | edit | edit | 1 | [DB-HATCH-008](../product/capabilities/10-hatch-fill.md) |
| SHX shape and big fonts, TrueType, OpenType | view | — | 1 | [DB-INTEROP-021](../product/capabilities/19-interoperability-standards.md) |
| Alias files (PGP) | data | data | 1 | [DB-CMD-010](../product/capabilities/02-command-interface.md) |
| Scripts (SCR) | data | data | 1 | [DB-AUTO-011](../product/capabilities/18-customization-automation.md) |
| Lisp source (LSP) and dialog definitions (DCL) | data | — | 2 | [DB-AUTO-015](../product/capabilities/18-customization-automation.md) |
| Layer state files (LAS) | data | data | 1 | [DB-LAYER-012](../product/capabilities/07-layers-properties.md) |
| UI customization files of other applications | — | — | — | Decision in [OQ-08](../product/open-questions.md) |
| Embedded objects (object-linking frames) | view, edit in place on Windows | view | 1 preserve, 5 edit | [DB-XREF-022](../product/capabilities/12-references-underlays.md), [DB-XREF-031](../product/capabilities/12-references-underlays.md) |
| CSV, XLSX | data | data | 2 | Data links, extraction, table export ([DB-INTEROP-018](../product/capabilities/19-interoperability-standards.md)) |
| KML, KMZ | data (location) | data | 3 | [DB-INTEROP-017](../product/capabilities/19-interoperability-standards.md) |

### 3D and reality data

| Format | Read | Write | Phase | Notes |
|---|---|---|---|---|
| STEP, IGES | data (solids and surfaces) | data | 3 | Through `arc-brep` ([DB-INTEROP-012](../product/capabilities/19-interoperability-standards.md)) |
| SAT | data | data | 3 | Subject to specification availability ([OQ-07](../product/open-questions.md)) |
| IFC | view and data as reference | — | 3 | [DB-INTEROP-011](../product/capabilities/19-interoperability-standards.md) |
| Rhino 3DM | view and data | — | 5 | Through a permissively licensed open reader ([DB-INTEROP-034](../product/capabilities/19-interoperability-standards.md), [DB-XREF-034](../product/capabilities/12-references-underlays.md)) |
| glTF, OBJ, STL, 3MF, OpenUSD | view (meshes) | view | 3 | [DB-INTEROP-014](../product/capabilities/19-interoperability-standards.md), [DB-M3D-051](../product/capabilities/15-3d-modeling-visualization.md) |
| Arc Scene | — | view and materials | 4 | Rendering through RenderBuilder ([DB-INTEROP-015](../product/capabilities/19-interoperability-standards.md)) |
| LAS, LAZ, E57 | view | — | 3 | [DB-REAL-001](../product/capabilities/16-point-clouds-geolocation.md) |
| IES photometric files | data | — | 4 | Light distributions ([DB-M3D-042](../product/capabilities/15-3d-modeling-visualization.md)) |
| Video (WebM, MP4 with open codecs) | — | view | 5 | Camera paths and walkthroughs ([DB-M3D-052](../product/capabilities/15-3d-modeling-visualization.md)) |

## Mapping principles

1. **Format crates produce neutral models; DraftBuilder owns the mapping.** `arc-io-*` crates parse
   and write formats; `draftbuilder-io` maps between those models and the drawing database.
2. **DWG and DXF map one to one.** Every object of a modelled class becomes the matching database
   object with all its fields; nothing is approximated on the native path.
3. **Keep the original.** Content that cannot be modelled is preserved (DWG, DXF) or the source file is
   kept and referenced (other formats).
4. **Units are explicit.** Imports declare the source unit and the drawing's insertion unit decides
   scaling; a unitless source is placed at the scale the user confirms
   ([DB-INTEROP-007](../product/capabilities/19-interoperability-standards.md)).
5. **Identifiers are mapped.** Source identifiers (handles, IFC global IDs, STEP entity names) are
   kept on mapped objects so updates and comparisons can find them again.
6. **Exports describe their simplifications.** Exploding a toolset object, flattening a 3D object or
   converting a newer object for an older version is listed in the loss report.

## Validation

- Every DWG and DXF the writer produces in CI is read back by DraftBuilder and by at least one
  independent reader that shares no code with it, run out of process. Object counts, handles,
  geometry within tolerance, symbol tables and preserved content are compared.
- PDF and SVG output is checked by independent parsers and by raster comparison with reference
  images.
- STEP, IFC and mesh exports are read by independent readers of those formats.
- Each format row carries its validation status in the release notes; a level is claimed only when
  its validation suite passes on all three platforms.

## Loss reporting

Every open, import, save, save-down and export produces a loss report
([DB-INTEROP-005](../product/capabilities/19-interoperability-standards.md),
[DB-INTEROP-009](../product/capabilities/19-interoperability-standards.md)). The report lists, per
object class: preserved unchanged, mapped, approximated (with method), dropped (with reason) and
invalidated foreign data. It is shown interactively, returned as structured data by the automation
protocol and written as JSON by the CLI, so pipelines can fail on unexpected losses.

### Report format

The open and save commands return the report as the `report` member of their result. It is the loss
report of `arc-io-dxf`, in the form of `schemas/loss-report.schema.json` of `arc-core`: a header with
the format (`dxf` or `dwg`), the version and the direction; a summary with the counts `mapped`,
`approximated`, `preserved`, `dropped` and `failed`; the items, each with its reason code, outcome,
severity, record kind, the handle of the first record, the object identifier when there is one, and
the arguments (`count`, or for `db.io.import_transform` the units and the factor); and `truncated`
when items were folded. The CLI prints the result as JSON, so a batch job can gate on the summary.

### Units on import

An import is scaled into the drawing's unit. The file's unit code (`$INSUNITS`) sets the source; the
factor is the one the DXF mapping applies, and the mapping reports it in `draft.dxf.units_converted`
with the source code, so a report never disagrees with the geometry. A file whose code the mapping
does not know, and a unitless file, convert nothing and are reported with `draft.dxf.units_unitless`.
Block content keeps the unit of its block record, and the drafting model converts a reference to it
when it draws. Linetype pattern lengths are not scaled by the DXF mapping yet (see arc-core).

### Saving

A save writes to a temporary file created exclusively beside the target, under a name with a random
part, and renames it over the target only when it is complete and synced. The temporary file takes the
target's permissions. A target that exists and is not a regular file (a directory or a link) is
refused before anything is written. On Unix the directory is synced after the rename; on Windows it is
not. A DWG target is refused: `DWGOUT`
writes DWG copies ([overview.md](overview.md#dwg-copies)).

### Preservation in DXF

A DXF import keeps the content the drafting model has no object for and writes it back on save: the
preserved entities and objects with their groups, the classes, the registered applications, the
extended data of mapped objects, the dictionaries and the header variables that are not derived, not
bound to a missing object and not names of missing table entries. Handle references of kept records
are rewritten to the handles the file is written with; a reference to nothing written is written as
the null handle and reported. The save writes its own `*Model_Space` and `*Paper_Space` block records,
one `*Active` viewport and its layouts, and does not keep the view, UCS and viewport tables from the
file, typed objects other than dictionaries (`XRECORD`, `LAYOUT`, `GROUP`), paper space entities or the
extended data of block records. A custom entity is kept, but it cannot be selected or moved. The rules and the list of items are in
[overview](overview.md#open-and-save).

### Plot style tables in DXF

DXF has no object for a plot style table; a layout only names one. DraftBuilder writes each table of the
drawing as an `XRECORD` of the root dictionary, under the entry `ARC_PLOT_STYLE_TABLE_<n>`, and reads it
back. Other applications do not use the record. Its groups, in this order:

| Group | Content |
|---|---|
| 90 | Version of the record, 1 |
| 1 | Name of the table |
| 70 | Kind: 0 color-dependent, 1 named |
| 3 | Description, if any |
| 71 | Starts a style: its color index, 0 to 255, or -1 for none |
| 2 | Name of the style, if any |
| 40, 41, 42, 43 | Color on paper as linear red, green, blue and alpha; absent for the color of the object |
| 62 or 4 | Index or name the color was chosen by, if any |
| 44 | Lineweight in millimeters; absent for the lineweight of the object |
| 45 | Ink in percent |
| 6 | Name of the linetype; absent for the linetype of the object |
| 72 | Line ends: 0 butt, 1 square, 2 round |
| 73 | Line corners: 0 miter, 1 bevel, 2 round |

A record of another version, with a value out of range, a linetype the file lacks or the name of an
earlier table is left out, and the report of the import counts it.

### Annotation scales in DXF

A text or dimension of a DXF file has one size and place. DraftBuilder writes an annotative text as its first
scale shows it, and a dimension at its own place with the sizes of its style. The scales are an `XRECORD` of
the root dictionary, under the entry `ARC_ANNOTATION_SCALES`, which DraftBuilder reads back. Other
applications do not use the record. Its groups, in this order:

| Group | Content |
|---|---|
| 90 | Version of the record, 1 |
| 40 | The N of the current annotation scale 1:N; absent when the drawing has none |
| 330 | Starts an object: its handle |
| 42 | For a viewport: its annotation scale, when it is not the scale of the viewport |
| 290 | For a text or dimension: whether it is annotative |
| 10, 20 | Offset of the position of a text, when its first scale has another one |
| 41 | Starts a scale: paper size over model size, 0.01 for 1:100 |
| 11, 21 | Offset of the position at this scale, if it has its own |
| 12, 22 | Offset of the text of a dimension at this scale, if it has its own |

Offsets are in drawing units, from the position of a text in the file and from the first point a dimension
measures from. A record of another version, a damaged object and an object that the drawing does not have are
left out, and the report of the import counts them.

### Status of the drawing formats

| Format | Read | Write | Validation |
|---|---|---|---|
| DWG | R13 to R2018 through `arc-io-dwg`; experimental for files that are not trusted, because parsing is not yet isolated in a worker process. Layouts, dimensions, tables, multileaders and images come as from DXF; meshes and entity types the DXF model does not map are reported | 2000 to 2018 as new copies that are read again and compared (`DWGOUT`); a save over a DWG file is refused | Unit tests in `arc-core`; the DraftBuilder tests cover the refusals and the mapping path |
| DXF | ASCII and binary, R12 to R2018 through `arc-io-dxf` | R2000 to R2018 (the writer refuses earlier targets) | Round-trip tests of this repository; the independent-reader check of [Validation](#validation) is not run in CI yet |

## Formats without a published specification

A proprietary format with a published specification or a permissively licensed open reader is read
natively behind an `arc-io-*` crate (DGN V7, Rhino 3DM). For every other proprietary format the
exchange goes through one of two routes defined by
[ADR-0017](https://github.com/ACKaraca/arc-suite/blob/main/docs/adr/0017-exchange-connectors-and-licensed-bridges.md):

- **Connectors.** A connector is an add-in that runs inside the user's own licensed copy of the other
  application, uses only its public API and writes or reads the Arc exchange package, which
  DraftBuilder opens with geometry, properties and identifiers ([DB-INTEROP-035](../product/capabilities/19-interoperability-standards.md)).
- **Licensed bridges.** A conversion library that its owner licenses to the user runs as a separate
  process; it is never distributed with DraftBuilder or required for a core workflow
  ([DB-INTEROP-036](../product/capabilities/19-interoperability-standards.md)).

Both routes produce loss reports like every other import and export.

## Deliberately unsupported

Reverse engineering undocumented formats or binaries is excluded because of the legal risk it carries;
the rows below follow from that rule or from license terms.

| Format or mechanism | Reason | Exchanged instead through |
|---|---|---|
| Proprietary formats without a published specification or open reader, read directly | Never reverse engineered | Connectors, licensed bridges, IFC, STEP, glTF, OpenUSD |
| Proprietary point cloud project formats read directly | No published specification | E57, LAS, LAZ, or a connector |
| FBX read directly | Available only through a proprietary SDK | glTF, OpenUSD |
| Compiled protected Lisp files | Undocumented compiled format | Lisp source files |
| Compiled native add-ins of other applications | Bound to another application's proprietary runtime libraries | WebAssembly plug-ins, the automation protocol, the Windows automation bridge |
| Raster codecs whose license forbids open distribution | License | GeoTIFF, TIFF, PNG, JPEG |
