# DraftBuilder architecture overview

This document describes the crates of this repository, how they use the `arc-core` foundation, the
main runtime flows, the product-specific subsystems, threading, performance targets, the automation
surface and the testing strategy. Suite-wide architecture is defined in
[`arc-suite`](https://github.com/ACKaraca/arc-suite) and its
[decision records](https://github.com/ACKaraca/arc-suite/tree/main/docs/adr) and is not repeated here.

## Crates

The repository follows the suite product template. Two crates are added because each has a real
second boundary: the Lisp-dialect interpreter runs in its own process, and toolsets are separately
enabled modules that share one framework.

| Crate | Kind | Responsibility |
|---|---|---|
| `crates/draftbuilder-model` | library, headless | The drawing database: DWG-aligned object types over `arc-draft`, owner tree, handles and stable IDs, symbol tables, dictionaries, extended data, preserved foreign objects, associativity rules (dimensions, hatches, arrays, fields, dynamic blocks, constraints), regeneration nodes, settings and the setting-name compatibility table |
| `crates/draftbuilder-commands` | library, headless | Every user-level command: parameter schema, non-interactive `run`, interactive prompt machine, option keywords, aliases, transparent-command eligibility |
| `crates/draftbuilder-io` | library, headless | Mapping between the drawing database and the neutral models of `arc-io-dwg` and `arc-io-dxf`, and between drawings and other formats (PDF, SVG, raster, IFC, STEP, mesh formats, point clouds, KML); loss reports |
| `crates/draftbuilder-lisp` | library, headless | Reader, evaluator and standard library of the Lisp dialect used by existing drawing routines; the loop of the process that runs a routine and asks the application for commands and settings; dialog definitions (DCL) as a declarative description (planned) |
| `crates/draftbuilder-toolset` | library, headless | Toolset framework: typed domain objects with property sets, styles and display representations, schedules, catalogs, projects, degradation to plain entities (phase 4; see [20-toolset-framework.md](../product/capabilities/20-toolset-framework.md)) |
| `crates/draftbuilder-ui` | library | Tools, panels (layers, properties, references, blocks, sheet sets, compare), cursor input, grips, command line integration, DCL dialog rendering |
| `toolsets/<name>` | libraries, headless | One crate per toolset on `draftbuilder-toolset`; created when the toolset starts |
| `apps/draftbuilder` | binary | Desktop application: wiring only |
| `apps/draftbuilder-cli` | binary | Headless CLI: open, convert, validate, audit, plot, publish, compare, run scripts and Lisp files, serve the automation protocol |
| `apps/draftbuilder-web`, `apps/draftbuilder-mobile` | binaries | Browser (WebAssembly) and tablet and phone entry points: wiring only, on the same crates ([ADR-0007](../adr/0007-web-and-mobile-targets.md)) |
| `apps/draftbuilder-com` | binary, Windows only | Out-of-process automation bridge, a protocol client ([ADR-0008](../adr/0008-windows-integration-crate.md)) |
| `crates/draftbuilder-windows` | library, Windows only | The FFI crate for object linking and the automation server ([ADR-0008](../adr/0008-windows-integration-crate.md)) |

```mermaid
graph TD
  subgraph draftbuilder
    APP[apps/draftbuilder] --> UI[draftbuilder-ui]
    CLI[apps/draftbuilder-cli] --> CMDS
    CLI --> LISP[draftbuilder-lisp]
    UI --> CMDS[draftbuilder-commands]
    CMDS --> MODEL[draftbuilder-model]
    CMDS --> IO[draftbuilder-io]
    IO --> MODEL
    TS[draftbuilder-toolset] --> MODEL
  end
  subgraph arc-core
    L6[L6 arc-ui, arc-app]
    L5[L5 arc-gpu]
    L4[L4 arc-draft, arc-view, arc-scene, arc-nodes, arc-io-*, arc-hub-api]
    L3[L3 arc-doc, arc-command]
    L2[L2 arc-brep, arc-solve]
    L1[L1 arc-geom, arc-mesh]
    L0[L0 arc-base]
  end
  APP --> L6
  UI --> L6
  UI --> L5
  MODEL --> L4
  MODEL --> L3
  MODEL --> L2
  IO --> L4
```

`draftbuilder-lisp` depends on no other crate of the suite; it never links the model, which keeps the
interpreter replaceable and the process boundary honest. An application runs a routine by starting its own
program again with a hidden argument, so no separate program has to be installed or found
([Lisp routines](#lisp-routines)).

## Use of `arc-core`

| Crate | Used for |
|---|---|
| `arc-base` | Stable identifiers, units, tolerances, colors (index, true color, color books), errors |
| `arc-geom` | Lines, arcs, ellipses, splines, polylines with bulges, regions and 2D booleans, offsets, intersections for trim, extend, fillet and object snaps, spatial indexes for selection and snapping, hatch boundary detection |
| `arc-mesh` | Polyface and subdivision meshes, mesh editing and smoothing |
| `arc-brep` | Solids and surfaces, booleans, fillets, shells, sections, mass properties, STEP exchange (phase 3) |
| `arc-solve` | 2D geometric and dimensional constraints, the parameter table and expression engine, dynamic-block parameter evaluation |
| `arc-doc` | Object store, transactions, operation journal, undo and redo, dependency graph and regeneration scheduler, external reference resolution, the `.draftb` sidecar package |
| `arc-command` | Command registry, parameter schemas, prompt machines, command-line parsing, macro recording, automation protocol endpoint, headless runner |
| `arc-draft` | Shared drafting model: entities, layers, linetypes, text and fonts, dimensions, hatches, blocks, tables, layouts, plot styles, annotation scaling, the sheet and plot pipeline |
| `arc-view` | Flat projection, hidden-line views and drawing views of 3D content |
| `arc-scene` | Arc Scene export to RenderBuilder |
| `arc-nodes` | Node graphs over commands (phase 4) |
| `arc-io-dwg`, `arc-io-dxf` | Neutral models of the DWG and DXF formats, readers and writers ([dwg-compatibility.md](dwg-compatibility.md)) |
| `arc-io-pdf`, `arc-io-mesh`, `arc-io-step`, `arc-io-ifc`, `arc-io-pointcloud`, `arc-io-geo` | Other formats ([interoperability.md](interoperability.md)) |
| `arc-io-dgn`, `arc-io-3dm` | Open readers for DGN V7 and Rhino 3DM (phase 5) |
| `arc-hub-api` | Opening and saving through Arc Hub, locks, versions, reviews, issues, change sets |
| `arc-gpu` | 2D and 3D viewport, drafting-quality lines, lineweights, hatches, text, picking, point clouds |
| `arc-ui`, `arc-app` | Docking workspace, command line, property grid, trees, palettes, settings, localization, plug-in loading, assistant panel |

## Runtime flows

### Command to view

```mermaid
sequenceDiagram
  participant In as Input (keys, pointer, script, Lisp, protocol)
  participant PM as Prompt machine
  participant Cmd as Command run
  participant Doc as arc-doc transaction
  participant DG as Dependency graph
  participant W as Regeneration workers
  participant V as Viewports
  In->>PM: tokens, points, picks
  PM->>Cmd: complete, validated parameters
  Cmd->>Doc: create, modify, delete objects
  Doc->>Doc: commit, append journal entry
  Doc->>DG: changed object IDs
  DG->>W: dirty nodes (associative objects, display lists)
  W-->>DG: results tagged with revision
  DG->>V: apply only results of the current revision
```

1. Input arrives as tokens. The prompt machine of the active command interprets them against its
   current prompt (point, distance, keyword, selection) and produces typed parameters. Scripts, Lisp
   routines and the protocol either drive the same prompt machine token by token or call `run` with
   complete parameters.
2. `run` validates parameters and changes the database inside one transaction. A failure rolls the
   transaction back; nothing reaches the journal.
3. The commit records element-level operations with before and after states in the operation
   journal, which drives undo, redo, history, compare and change sets.
4. The dependency graph marks dependents dirty: associative dimensions, hatches, arrays, fields,
   dynamic block representations, constraint systems, toolset objects and display lists.
5. Regeneration runs on worker threads; each result carries the revision it was computed from and is
   discarded if the document moved on. Viewports draw from display lists, never from the database.

### Open and save

Opening reads the file through `arc-io-dwg` or `arc-io-dxf` into a neutral model, maps it into the
drawing database in parallel per block record, keeps unmapped content in the preservation store and
builds a preservation report. Saving maps the database back to the neutral model, merges preserved
content, writes to a temporary file and replaces the target atomically. The sidecar package is
written in the same save. Details are in [dwg-compatibility.md](dwg-compatibility.md).

### Plot and publish

A layout is turned into a sheet description by the shared `arc-draft` sheet pipeline (viewports
clipped and scaled, plot styles resolved, lineweights in paper units) and written by `arc-io-pdf`,
the SVG writer or the raster backend. Plotting runs on a snapshot of the document revision, so editing
continues during background plots.

## Product-specific subsystems

| Subsystem | Crate | Notes |
|---|---|---|
| Drawing database layer | model | Owner tree, handle seed and allocation, symbol tables, dictionaries, reserved records; see [domain-model.md](domain-model.md) |
| Preservation store | model, io | Keeps unknown classes, objects, extended data and unmapped fields with their owner links ([ADR-0003](../adr/0003-lossless-preservation.md)) |
| Associativity engine | model | Regeneration nodes for associative dimensions, hatches, arrays, fields, leaders, center marks, dynamic blocks and constraints |
| Display list builder | model, `arc-gpu` | Curve tessellation, linetype generation, hatch line generation, text shaping including shape fonts, proxy graphics; parallel per block record and tile |
| Command line and prompt machines | commands, ui | See [command-line.md](command-line.md) |
| Settings and compatibility names | model | Typed DraftBuilder settings with scopes (drawing, profile, session) and a table of widely used setting names accepted from scripts, routines and drawings |
| Reference manager | model, io | Path resolution, nested references, cycle detection, demand loading, reload on change |
| Lisp host | lisp | Out-of-process interpreter speaking the automation protocol |
| Toolset framework | toolset | Typed objects stored as custom objects with proxy graphics and plain-entity fallbacks ([ADR-0006](../adr/0006-toolset-objects-degrade-to-entities.md)) |

## Web and mobile targets

The browser, tablet and phone builds compile `draftbuilder-model`, `-commands`, `-io` and
`-toolset` and the same `draftbuilder-ui` for `wasm32`, iOS and Android
([ADR-0007](../adr/0007-web-and-mobile-targets.md)). Platform facilities (files, storage, camera,
location) come through `arc-app`. Each registered command carries a target-availability flag, so
staging from viewing to full 2D editing is a release decision. An offline replica holds the drawing,
its journal and pending change sets; synchronization and shared sessions use `arc-hub-api`.
Components that cannot run on a device, such as the Lisp host, run as Arc Hub jobs.

## Threading and background work

- The UI thread handles input, layout and drawing of the interface; it never waits on the database.
- Each open drawing has one writer: commands run on that document's command thread. Readers
  (regeneration, plotting, saving, compare) work on immutable snapshots, which structural sharing in
  `arc-doc` makes cheap.
- Regeneration, file mapping, hatch generation, text shaping and selection queries over large sets
  run on a shared worker pool, partitioned by block record and spatial tile.
- Background jobs (plotting, publishing, point cloud indexing, reference reloads, audits, saves) are
  cancellable, report progress and apply results only to the revision they started from.
- The Lisp interpreter runs in its own process; a runaway routine is stopped without affecting the
  drawing, and its partial transaction is rolled back.

## Performance targets

Targets are acceptance budgets on a reference workstation defined in the suite engineering standards;
they are design goals, not measurements.

| Target | Budget | Rationale |
|---|---|---|
| Open a 100 MB drawing with 2 million entities | Interactive within 10 s; full regeneration continues in the background | Large survey and site drawings of this size are routine |
| Pan and zoom | 60 frames per second with 5 million visible segments | Navigation must never stall drafting |
| Typical modify command on up to 10,000 objects | Committed and displayed within 100 ms | Keeps keyboard work fluid |
| Regeneration after a single edit | Dependents updated within 50 ms | Associative objects must appear to follow the cursor |
| Object snap and selection preview | Under 8 ms per pointer move | Snapping must keep up with the pointer |
| Save | Not slower than open for the same drawing | Frequent saving must stay cheap |
| Lisp entity access | 20,000 entity reads or writes per second through batched protocol calls | Existing batch routines must stay practical out of process |

The targets remain design goals until they are measured on reference hardware. The hidden `bench`
subcommand of `draftbuilder-cli` times what it can headless: it builds a drawing of a given size and seed
through the drawing commands, saves and opens it, and times the modify commands with their undo and redo
(`cargo run --release -p draftbuilder-cli -- bench --entities 100000 --work <dir> [--format json]`). It
is not part of `cargo xtask ci` and asserts no time. Pan and zoom, snapping and Lisp access are not
measured by it.

## Automation surface

Every capability is reachable through the command registry. The registry is exposed through menus
and panels, the command line, macro recording, scripts, the Lisp interpreter, the Arc Automation
Protocol, the Model Context Protocol endpoint, the Python client, the headless CLI, node graphs
(phase 4) WebAssembly plug-ins (phase 3) and, on Windows, the automation bridge (phase 5). The same commands
run as Arc Hub jobs through the CLI.
See [command-line.md](command-line.md) and
[18-customization-automation.md](../product/capabilities/18-customization-automation.md).

## Implemented in M0

Milestone M0 ([roadmap](../roadmap.md)) built the part of the structure above that proves the
mapping onto `arc-doc` and `arc-draft`. Everything not listed here is still design.

| Part | State |
|---|---|
| Crates | `draftbuilder-model`, `-io`, `-commands`, `apps/draftbuilder` (over the `arc-app` shell, without a `draftbuilder-ui` crate: the viewport, outliner, property grid and command line panels of `arc-app` are enough), `apps/draftbuilder-cli`, `xtask`. The foundation is one pinned revision of `arc-core`. |
| Document type set | The drafting types of `arc-draft`. The drawing database adds no object types. |
| Handles | The bindings are the source map of `arc-doc` that `arc-draft-dxf` writes on import (format `dxf`, document label `drawing`) and reads on export. `draftbuilder-model` is a view over it. |
| High-water mark, fingerprint | `draftbuilder-model` keeps these two as `arc-doc` foreign data rows: the highest handle the drawing has had (the `floor` of the export) and the fingerprint with its origin (file or assigned). Rows are journaled, undone with the commands that wrote them and saved in the package; the rows a save records are the exception, which no undo covers. Rows of deleted objects stay, so a handle is not issued again, and bind the object again when undo or redo brings it back. |
| Stable IDs | `stable_id` computes the version 5 UUID over the fingerprint and the handle (ADR-0002). Nothing is stored for it, and the journal still addresses objects by their `arc-doc` identifier. |
| Open | `draftbuilder.drawing.open_dxf` reads the file with `arc-io-dxf`, plans the import with `arc-draft-dxf` (source document label `drawing`) and applies it in one undoable transaction; the import binds every object it creates from a file object to its handle. |
| Save | `draftbuilder.drawing.save_dxf` exports the model space with `HandlePolicy::KeepSources` and the high-water mark as floor, keeps the fingerprint (or assigns one and says so in the report), writes a new version GUID on every save and a new fingerprint for an independent copy. Objects the file did not have get handles above the floor; the command records them as bindings, one new row each, which raise the mark. The record is bookkeeping: it is journaled but is no undo step and leaves the redo stack alone, so undo after a save undoes the user's last edit and a save never shows in the step list. A recorded handle stays with its object through undo and redo, and is never given to another object. |
| Reports | The loss and preservation report of `arc-io-dxf` and `arc-draft-dxf` (which names repeated and reassigned handles) is returned by both commands, with the product item `db.io.fingerprint_assigned`. |
| Move | Superseded: `MOVE` (alias `M`) is `draftbuilder.modify.move` (see the modify section); `core.draft.entity.transform` stays reachable by its identifier. |
| CLI | The shared subcommands of the Arc suite with the product's drafting validators installed on every document and `view.render` answered by the drafting renderer, and `render` (the model space to PNG through `arc_app::render`). A script opens, moves, undoes (`history.undo`) and saves over `serve --stdio --create`. |
| Application | The viewport draws the model space through the drafting extractor of `arc-gpu`. DXF is a native format of the application: a `.dxf` opens and saves through its own open and save path with `open_counted` and `save_document`. A `.dwg` opens the same way and is not overwritten: saving asks for a DXF file, `DWGOUT` writes a [DWG copy](#dwg-copies), and the DWG file stays as it was. When entities of the file are missing from the drawing, a message above it gives their number and kinds until the drawing is saved to another file. Shell messages come from the shared catalogs of `arc-app`. |
| Working file | The CLI works on a document package with the extension `draftb`, which holds the drawing database of an opened DXF drawing so that several processes can work on it. The sidecar of [ADR-0001](../adr/0001-drawing-database-is-the-model.md), which accompanies the native `.dxf` file, is not built yet; a `.dxf` opened in the application has no package, no edit lock and no recovery journal. |

Handles that a saved file keeps are those of the layers, linetypes, text styles, block records
(the `BLOCK_RECORD` entries) and the entities of the model space and of blocks that were in the
opened file. Handles it does not keep:

- the `BLOCK` and `ENDBLK` records of blocks, the `TABLE` headers and the `VERTEX` and `SEQEND`
  records of classic polylines, which are not objects of the drafting model (a classic polyline is
  written as a lightweight polyline with the handle of its `POLYLINE` record);
- the viewport (`VPORT`), view and UCS tables, the paper space, and the model space and paper space
  block records, which the export writes itself (one `*Active` viewport, the export's handles for the
  block records); the layouts and their dictionary are the export's, and the root dictionary keeps
  0xC unless an object holds it.

DXF preservation at the pinned foundation revision (`arc-draft-dxf`). Kept, with the
groups as stored: preserved entities and objects of classes the model does not type; the extended
data of mapped objects; the `CLASS` records (the instance count is recomputed); the registered
applications (`ACAD` is added when the file has none, and an application that extended data names
is added with a new handle); the dictionaries, whose entries are merged into the written root
(entries whose targets are not written are dropped). Handle references of kept records are
rewritten through the map of source numbers to written handles; a reference to a record that is not
written is written as the null handle and reported (`draft.dxf.reference_nulled`), and a preserved
object whose owner is not written is owned by the root (`draft.dxf.owner_substituted`). Header
variables are kept, except the derived bounds and times, the code page, names that are not table
entries, and handle values whose object is not written; each is reported. Not kept: typed objects of
the OBJECTS section other than dictionaries (`XRECORD`, `LAYOUT`, `GROUP`), the `VIEW` and `UCS`
tables, paper space entities, the `BLOCK` and `ENDBLK` records, polyline vertices and sequence ends and the
attribute records of an insert (their extended data is reported as omitted), and the extended data
of entities the import does not map. A custom entity is a
preserved record, not a drafting object: the window cannot select it and `MOVE` cannot move it.
- the standard linetypes (`Continuous`, `ByLayer`, `ByBlock`), which the export writes itself when
  the document has no linetype of that name;
- the attribute definitions and attribute values of blocks, paper space entities and objects of
  types `arc-draft` has no object for, except records kept as foreign data, which keep theirs;
- objects of a file that repeats a handle, after the first occurrence.

Known limits of the prototype: undo history does not survive a restart, so `history.undo` works
inside one `serve` session; a save that records handles is a step in the history, and undoing it
forgets the records (the process-wide mark keeps the written handles from being issued to another
object while the process lives, but a later process that opens the package continues from the
lower mark in the document); and one drawing per document: opening a second file into a document
is refused.

### Commands and formats added after M0

| Part | State |
|---|---|
| Vocabulary and name forms | `draftbuilder-commands` holds the typed names and aliases in one table (`vocabulary`), applied to the registry through arc-command's user aliases. One product name resolver (`names::resolver`, installed by `registry()`) reads the prefixes: `_NAME` (the English name), `-NAME` (the prompt form, flag `no_dialogs`) and `.NAME` (the built-in command, flag `builtin_only`, user aliases never consulted). The resolver decides from the name alone: a prefixed identifier resolves to its command whenever the command is registered, including commands registered after the resolver was installed, and the registry reports `cmd.unknown` for one it does not hold. The command line, the protocol, macros, scripts and the CLI `run` subcommand all read them through the registry, and the CLI rewrites nothing. No command reads the flags yet, since none opens a dialog. Completion ignores surrounding whitespace, and the built-in form offers only the names it resolves. See [command-line.md](command-line.md#aliases-and-command-resolution). |
| Open | `draftbuilder.drawing.open` reads a DWG file through `arc-io-dwg` (R13 to R2018, experimental for files that are not trusted) or a DXF file. The content decides the format: a DWG version signature, or the section markers of a DXF; the file name decides only when the content names neither. `draftbuilder.drawing.open_dxf` reads DXF only. The reader's report is merged into the plan's report. |
| Units | An optional `unit` is the drawing's unit. The content is scaled by the factor the DXF mapper applies, and the report carries the mapper's own item: `draft.dxf.units_converted` with the source code and the factor, or `draft.dxf.units_unitless` when nothing is converted. Model-space geometry and text heights are scaled. Block content keeps the unit of its block record; the drafting model converts a reference when it draws. |
| New | `draftbuilder.drawing.new` creates an empty drawing from the metric or imperial default, or from a template drawing (DWG or DXF). A template contributes its layers, linetypes, text styles, dimension styles and unit. Its geometry, blocks, objects, layouts and page setups are not copied, and its handles are not kept. A new drawing has no report. |
| Save | `draftbuilder.drawing.save` and `draftbuilder.drawing.save_dxf` write DXF for versions 2000 to 2018. The target must be a regular file or absent: a symbolic link is refused (`db.cmd.target_not_file`) and never replaced or followed, as before, and a read-only file is refused (`db.cmd.target_read_only`); both are left as they were. The save is refused with `db.cmd.export_drops_objects` (kind and count named) when the export drops an object of a kind the product creates, and nothing is written. An array the export cannot place is such a drop: a path it cannot read, a block it cannot name, or more items than an array may hold after its path changed. An array the export writes as block references does not refuse the save; it is reported as approximated and counted in the save result's `arrays_as_references` field. Every other kind the product creates is written, and a dropped kind the product does not create is only reported in the loss report. The file is written to a temporary file that `Context::create_new` creates exclusively beside the target under a name with a random part; the temporary file takes the target's permissions on its open handle before any byte is written, is written, synced and closed, and `Context::replace_file` renames it over the target. The handles of the drawing are recorded before the file is written (the invoker commits the record, then the command writes the file), so a file never holds a handle the document does not know and a failed write only burns handles; a failed directory sync on Unix after the replace is not an error but a warning in the result (`warnings`). A failed save before the replace removes the temporary file and leaves the target as it was. In the application's native save the application creates the temporary file and the command writes it; the application then renames it over the target without the target's permission bits, a gap listed below. A DWG target is refused, because DWG writing is not available. |
| Audit | `draftbuilder.drawing.audit` reports owner, handle-binding and curve geometry findings. It lists at most the session's record limit and counts the rest. It repairs nothing. |
| Purge | `draftbuilder.drawing.purge` removes unused layers, linetypes, block definitions and styles. With `repeat` it makes passes until nothing more is unused, up to 64 passes; a preview runs the same passes and rolls them back, so it lists what a run removes. Protected names are kept per category: layers `0` and `Defpoints`, linetypes `Continuous`, `ByLayer` and `ByBlock`, and the text style `Standard`. A name that a preserved record of the file contains is kept too. |
| Reports | Open and save return the loss report, which the CLI and the protocol return as JSON ([interoperability.md](interoperability.md#report-format)). |
| Selection | `draftbuilder.select.window`, `crossing`, `window_polygon`, `crossing_polygon`, `fence`, `all`, `last`, `previous`, `filter` (typed `FILTER`) and `similar` return the objects of a space (the model space by default, or any space or block definition named by `space`). Each is a pure function over the snapshot in `select::methods` and `select::query`, with its candidates from `select::candidates`. An entity is tested by its display-list curves with the exact tests of `arc-geom`: inside means every stretch of the curve between its crossings with the boundary lies inside, touching counts, and crossing means any part inside or meeting the boundary. A stroke gives its whole curve, a fill, mask or region its boundary, a block reference all of its flattened primitives, a dimension its strokes and a hatch its boundary and pattern. Text in a stroke font is tested by its curves; text in an outline font by the box of its glyph positions. An entity that is invisible or on an off or frozen layer is never picked; one on a locked layer only with `include_locked`. `previous` applies the same rules to the set it is given, in its order, without repetition. A rectangle with no width or no height is refused (`db.cmd.selection_invalid`). An entity whose display list cannot be built is counted in `skipped` rather than dropped silently. A set argument (`objects`) holds at most 10,000 identifiers and not more than the session's array-length limit (`db.cmd.limit_exceeded`). Names in filters compare with the product's fold (see the layers row). The commands are read-only: they change no document state and create no undo step. The session's current selection is the set `mode` (`replace`, `add`, `remove`) and `within_current` combine with, and the result becomes the session's selection (`Context::set_selection`; the current set becomes the previous one). `previous` is the session's previous selection. `last` is the topmost object (draw order), supplied by the session hook `with_hooks`. The session holds the selection, so a command reads the same set in the protocol, the CLI and the tests. The cycling order of overlapping candidates is a pure function (`select::cycle`). |
| Layers and properties | `draftbuilder.layer.create` (typed `LAYER`) creates a layer; `draftbuilder.layer.rename` renames one. Names are compared by one fold, `fold::fold`: each character is replaced by its uppercase form, one character at a time (`char::to_uppercase`, so `ß` folds to `SS`). The fold does not depend on position, and it does no trimming and no normalization: a leading space is part of a name, and a composed letter differs from its decomposed form. Turkish letters follow the rule without a locale: `çizgi` and `ÇIZGI` are one name, `ÇİZGİ` is another name (dotted `İ` stays `İ`), and `çızgı` (dotless `ı`) is the same name as `çizgi`. Uniqueness on create and rename, lookup by name, the protected names of purge and the values of selection filters all use this fold, so they agree. Layer `0` and `Defpoints`, in any letter case, cannot be renamed, deleted or merged away (`db.cmd.layer_special`). A layer named by a preserved record of the file keeps its name, by purge's rule (a name that a preserved record contains): rename, delete, delete with contents and merge refuse it (`db.cmd.layer_preserved`). `draftbuilder.layer.delete` removes unused layers; any object that refers to the layer, an entity or a viewport's layer override, refuses it with `db.cmd.layer_in_use`, naming the kind of the referrer. `draftbuilder.layer.delete_with_contents` (`LAYDEL`) removes a layer with every object on it, including objects inside block definitions; it refuses a locked layer that has contents, and it refuses when a dependent object outside the removal sits on a locked layer, because a dimension follows its geometry and would be rewritten. `draftbuilder.layer.merge` (`LAYMRG`) moves the objects of source layers, including block content, to a target and removes the sources; it refuses a locked source or a locked target when the sources have contents, and then nothing changes. Edits to objects on a locked layer are refused with the foundation's `draft.layer.locked`: the foundation's commands refuse them, and the product's commands that write entities directly (property change and match, layer change and match) apply the same one-line rule, because the foundation's check is not public. A property match also refuses a locked source layer, since the copy moves the destinations onto it. `draftbuilder.layer.modify` sets the flags, color, linetype, lineweight, transparency and description of layers; `draftbuilder.layer.on`, `off`, `freeze`, `thaw`, `lock` and `unlock` (typed `LAYON`, `LAYOFF`, `LAYFRZ`, `LAYTHW`, `LAYLCK`, `LAYULK`) act on the layers of chosen objects; `draftbuilder.layer.change` and `match` (`LAYMCH`) move objects to a named layer or to the layer of a source. `draftbuilder.property.change` (typed `CHPROP`, `CHANGE`) and `draftbuilder.property.match` (`MATCHPROP`) set and copy the layer and appearance of objects, with their sources (ByObject, ByLayer or ByBlock). Colors are index colors with their source kept; transparency of a layer is limited to 90 percent. `LINETYPE` is the typed name of `core.draft.linetype.load`. A new drawing holds layer `0`; opening a file without one creates it, and the report carries `db.io.layer_zero_created`. Opening a file whose layer names differ only by case reports the number of such groups (`db.io.layer_name_case_duplicate`): the importer reads each group as one layer. The header variable `$CLAYER` is not stored: the product's save writes only the fingerprint, version GUID and handle seed, and the foundation's export writes `$INSUNITS` and `$HANDSEED`, so a rename cannot leave a stale current-layer name, and there is no current layer to refuse to delete. Session layer state and viewports: `draftbuilder.layer.previous` (`LAYERP`) restores the layer settings that the last kept layer change replaced, one change per use, up to ten changes of the session. Each kept change records the values before and after it. A change whose after values no longer match the drawing (undo took it back, or the layer changed since) is skipped; when no kept change matches, the command fails with `db.cmd.layer_previous_none`. A change too large for one session value is not kept: it leaves a stop, the history older than the stop is dropped, and `LAYERP` refuses at the stop with `db.cmd.layer_previous_unkept` until a newer layer change is recorded, so it never steps across a change it cannot undo. A failed command keeps no session writes, so the removal of skipped changes persists only when a restore succeeds. A layer command never fails because its history could not be stored. `draftbuilder.layer.isolate` (`LAYISO`, mode `off` or `lock`) keeps the layers of chosen objects and turns off or locks the others, remembering each flag it changed with the value it wrote. `draftbuilder.layer.unisolate` (`LAYUNISO`) writes back only the flags that still hold the value the isolation wrote: a flag the user changed since is left as set, and the command fails with `db.cmd.layer_state_changed`, keeping the record, when none of the layers can be accounted for. `draftbuilder.layer.walk` (`LAYWALK`) shows the layers that match names or wildcard patterns, one group per call, and `draftbuilder.layer.walk_end` restores visibility the same way, or keeps it. Isolation and walk records are session state, not drawing state, and do not follow undo: after undo of an isolation the flags are at their base values, which count as restored. Undo of an unisolate leaves the layers isolated with no record, so `LAYUNISO` then reports `db.cmd.layer_not_active`. Every record stores the fingerprint of the drawing it was made on; a command refuses a record of another drawing with `db.cmd.layer_state_other_drawing` and does not consume it. A session is not tied to one drawing: the application shares one session across its open drawings, and the command line gives one session per run. The fingerprint is taken from the command's id generator, so two drawings made at the same seed share a fingerprint and the check cannot tell them apart. A record holds about a thousand layers at most (`db.cmd.limit_exceeded` beyond that). `draftbuilder.layer.viewport_isolate` (`LAYVPI`) freezes the layers of chosen objects in every viewport except the one named; `draftbuilder.layer.viewport_freeze` (`VPLAYER`) freezes, thaws or resets layers in chosen viewports; `draftbuilder.layer.viewport_override` and `viewport_clear` replace and remove a layer's color, linetype, lineweight and transparency inside a viewport, in the foundation's layer overrides of the viewport. Colors of layers and of objects take a true color `[red, green, blue]` as well as an index; a true color has no palette source and is written as RGB. `draftbuilder.property.change` sets the continuous dash pattern of polylines (`continuous_pattern`) and leaves other entities as they are; `draftbuilder.property.summary` (`PROPERTIES`) reports the properties that the chosen objects share and those that differ, by category, optionally for one object type. Each command writes its fields in one transaction, so it is one undo step. Layer 0 of a new drawing gets a handle on save and keeps it on the next save. |

Not implemented yet in selection and layers: the grip modes and several hot grips at once (see the window section); highlight and rollover tips (picking by a click goes through the controller's `ObjectPicker`); the selection prompt keywords `group`, `box`, `sub-object` and `object`; the Space key that cycles window, crossing and fence while a lasso is dragged (a host gesture state); the setting that makes new picks replace or add to the selection, and the setting that turns off the noun-verb use of a selection (the settings catalog is not part of this change); selection cycling of overlapping candidates; groups; selection isolation and hiding; selection by name of a saved filter; properties by size; layer states (DB-LAYER-009 to 012); reference layers and the layer fade; the freeze default for new viewports; plot-style and display toggles of viewport overrides; complex linetype drawing and paper-space linetype scale; color books; the panels. The foundation (the pinned revision) lacks: no selection record for a transaction without operations (`arc-command` protocol `run.rs` and `arc-doc` `commit.rs`); `arc-command` caps a session selection at 10,000 identifiers (`protocol/events.rs`, `MAX_SELECTED`); no hook for `last` in the protocol server or in the application's own UI session (`arc-command` `protocol/mod.rs`, `ServerConfig::session`; `arc-app` `application.rs`, `default_session`), so `last` works where the product builds the session (`draftbuilder_commands::with_hooks`); the commit name check compares bytes (`arc-draft` `validate.rs`; the product checks names by its fold on create and rename); no creation order for `last` beyond the draw order of the model space (the `arc-doc` handle orders storage slots, `store.rs`); outline text exposes glyph positions only (`arc-draft` `display.rs`, `Shape::Glyphs`); the layer lock check is not public (`arc-draft` `lock.rs`), so the product repeats its rule for the entities it writes directly.

### Drawing commands (Phase-1 rows of DB-DRAW)

The drawing commands are the `draftbuilder.draw.*` family in `draftbuilder-commands` (`draw`, one
module per family, pure constructions in `draw/geometry.rs`, shared creation in `draw/create.rs`).
Each command has typed parameters for the complete form and a prompt machine for the typed form.
Each command ends in one transaction: a command that creates several entities (LINE, PLINE with
its segments, RECTANG with fillet) is one undo step. Points typed or picked in a prompt go through
the foundation's point entry, so `x,y`, `@x,y`, `@d<a`, `d<a`, the direction lock `<a` and direct
distances after a pointer direction are read by the foundation. Prompt defaults are shown in angle
brackets. The typed prompt form has no preview; the interaction controller draws the rubber line in its outputs (`Outputs::band`).

New entities go to the model space on the current layer, with the current color, linetype, lineweight,
transparency and linetype scale of the drawing settings; `Creator::new` is the one place that reads them. Coordinates in the typed parameters are numbers in the
drawing's units (the unit of its model space); a unitless drawing takes meters. Prompt answers are
converted to the same units. Angles are radians, counterclockwise from the positive x axis; the
prompt form reads a bare angle with the session's angle context unit (degrees).

| Capability ([rows of 05-draw-2d](../product/capabilities/05-draw-2d.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Line | `draftbuilder.draw.line` (`LINE`) | Chain of separate lines; close; undo; finish; typed and prompt forms; continuation from the end of the last line or arc of the model space (`continue_last`, prompt option `continue`); the last is the top of the draw order, the newest on a tie (the largest identifier, time-ordered); more than 10000 points are refused | None |
| Construction line | `draftbuilder.draw.xline` (`XLINE`) | Through two points; horizontal; vertical; angle through a point; repeats until finish; undo | Bisector and offset options (they need a picked line or angle) |
| Ray | `draftbuilder.draw.ray` (`RAY`) | One ray per through point; undo | None |
| Polyline | `draftbuilder.draw.polyline` (`PLINE`) | Line and arc segments; per-segment start and end widths, or half-widths in the prompt form; undo; close with a straight segment; arc methods second point, center, included angle, radius, direction; tangent continuation; length continuation along the last segment | Closing with an arc; the typed form takes bulges, not arc parameters |
| Rectangle | `draftbuilder.draw.rectangle` (`RECTANG`) | Corners; rotation and corner; dimensions and area with the side point choosing the quadrant; width, fillet radius (the foundation's corner fillet) or chamfer distance (exclusive), elevation and thickness, typed; in the prompt form as keywords on the first-corner prompt, so two corners finish the command | None |
| Polygon | `draftbuilder.draw.polygon` (`POLYGON`) | 3 to 1024 sides, inscribed, circumscribed, by an edge | None |
| 3D polyline | 3D polyline (`3DPOLY`) | Not built | No 3D polyline entity in `arc-draft` |
| Legacy polylines | Legacy polylines | Read and written through DXF import, as lightweight polylines | Read-back as legacy objects; the conversion command |
| Circle | `draftbuilder.draw.circle` (`CIRCLE`) | Center and radius; center and diameter; two points; three points; tangent to two objects with a radius (typed: lines, segments and circles, with the object identifier and a pick point) | Tangent to three objects; tangent to arcs and polylines; the pick in the prompt form |
| Arc | `draftbuilder.draw.arc` (`ARC`) | Three points; start, center and end; start, center and angle; start, center and chord length (a positive chord turns counterclockwise, a negative one clockwise, a chord equal to the diameter is a half turn); start, end and radius; start, end and angle; tangent continuation from the last line or arc of the model space (typed `continue` method, prompt option `continue`) | None |
| Ellipse | `draftbuilder.draw.ellipse` (`ELLIPSE`) | Axis endpoints and other semi-axis; center and semi-axis; rotation about an axis (minor semi-axis is the radius times the cosine of the rotation); elliptical arcs by start and end parameters | Isometric circles; rotation in the axis form |
| Donut | `draftbuilder.draw.donut` (`DONUT`) | Rings at repeated centers; inside diameter zero gives a disc | Fill display (a setting) |
| Spline | `draftbuilder.draw.spline` (`SPLINE`) | Fit points (degree 3 in the prompt form); control vertices with a degree (typed) | Fit tolerance; end tangents; converting spline-fit polylines; control vertices in the prompt form |
| Helix | Helix (`HELIX`) | Not built | No helix entity or sweep path in `arc-draft` |
| Point | `draftbuilder.draw.point` (`POINT`) | Point entities at positions; repeats until finish | The drawing-wide point style (a setting) |
| Divide, measure | `draftbuilder.draw.divide` (`DIVIDE`), `draftbuilder.draw.measure` (`MEASURE`) | Points at equal arc-length parts (open curves get segments minus one points; closed curves get one per part); points at a fixed interval from the end nearer the pick (closed curves: from the point nearest the pick, forward); a length that places no point is refused; typed and prompt forms | Block references in place of points (no block insertion in these commands); infinite lines, rays and xlines are refused |
| Sketch | Sketch | Not built | Needs the pointer's free movement |
| Region, boundary | Region, boundary | Not built | The type set has no region entity (region creation needs one). Boundary: the foundation's boundary tracing (`arc-geom` `trace_region`) never bridges gaps, which the row requires |
| Wipeout | `draftbuilder.draw.wipeout` (`WIPEOUT`) | Mask from corner points (three or more, closed) or from a closed polyline picked by identifier (kept as it is); typed and prompt forms; a boundary with no area is refused (enclosed area, bulges included, at most the linear tolerance squared), and the prompt refuses Enter before three corners and a corner equal to the previous one | The frame is always off for now (the per-wipeout frame stays off, and the drawing-wide frame setting, shown, hidden or not plotted, is not built) |
| Boundary | `draftbuilder.draw.boundary` (`BOUNDARY`, `BO`) | The outline of the area around each point, and of the islands in it, as new closed objects: polylines, or a circle or an ellipse that is an outline by itself. An outline with a part of an ellipse has short segments there | Region objects; gaps that are bridged; a chosen set of objects; splines as edges |
| Revision cloud | `draftbuilder.draw.revcloud` (`REVCLOUD`) | A closed polyline of arcs along a rectangle, a polygon or an entity, which the cloud replaces. Each side is divided into equal chords as near to the arc length as it allows; the arcs bulge outward, or inward with `reversed`; the last arc length is offered again | Free-hand path; calligraphic style; separate minimum and maximum arc lengths |
| 2D solid and trace; fill display | 2D solid and trace; fill display | Not built | No trace or solid entity in the type set; no fill display setting in the foundation or the settings |
| Multiline and multiline styles | Multiline and multiline styles | Not built | No multiline types in `arc-draft` |

The Phase-2 and Phase-3 rows of the capability document are not part of this family.

Not implemented yet: a read-only open and an initial view; saving a DWG file in place; DXF writing
for R12 to R14; the DWG fingerprint and handle seed, which `arc-io-dwg` does not carry (a DWG drawing
gets an assigned fingerprint, and its handle mark is the highest bound handle, not the file's seed);
the directory sync on Windows; the independent-reader check in continuous integration; the
status-bar indicator; a human-readable report beside the JSON; placement of imports by insertion point
or geographic location; audit repairs; purge of empty text and of application names; layouts and page
setups of templates; scaling of linetype pattern lengths on unit conversion (the DXF mapping does not
scale them yet, see arc-core).

### Modify commands (Phase-1 rows of DB-MOD)

The modify commands are the `draftbuilder.modify.*` family in `draftbuilder-commands`, one module per
family under `modify/` (`transform`, `erase`, `array`, `explode`, `stretch`, `trim`, `offset`, `corner`,
`breaking`, `join`, `lengthen`, `reverse`, `pedit`, `change`, `flatten`, `order`, `overkill`). Each command has a typed form and a prompt machine that ends in the same
invocation, so one invocation is one undo step. The product's own writes apply the foundation's rules:
entities on a locked layer are refused with `draft.layer.locked`, and a copy of an entity that refers to
another entity (a path array) is refused with `db.cmd.copy_associated`; dimensions and hatches are copied.
Transforms go through the foundation's entity transform (`arc_draft::apply_entity_transform`), so the
foundation's refusals (associated objects, text mirror, kinds that cannot take a transform) pass through
with their own codes. Geometry changes use `arc-geom` (`trim`, `extend`, `split_at_parameters`, `offset`,
`fillet`, `chamfer`, `join`, the polyline corners).

| Capability ([rows of 06-modify-2d](../product/capabilities/06-modify-2d.md)) | Command (typed name, alias) | Built | Not built |
|---|---|---|---|
| Move | `draftbuilder.modify.move` (`MOVE`, `M`) | A displacement, or a base point and a second point; in place | Drag |
| Copy | `draftbuilder.modify.copy` (`COPY`, `CO`) | Copies to one or several target points (single, multiple); the source stays. An array of a set count, spaced by the base-to-second vector or fitted so the last copy lands on the second point (typed `array`, prompt keyword `array`). Objects times copies must fit the session array limit (`db.cmd.limit_exceeded`), and every point must be finite, all checked before any copy | Copies by a typed displacement vector (the targets are points from the base) |
| Rotate | `draftbuilder.modify.rotate` (`ROTATE`, `RO`) | An angle or a reference pair; the copy option. The prompt form takes the reference angles as typed angles or as picked points (the direction from the base to the point); a picked point at the base is refused | Picked reference points in the typed form (it takes numbers) |
| Scale | `draftbuilder.modify.scale` (`SCALE`, `SC`) | A factor or a reference length; the copy option. The prompt form takes the reference length as a typed length or the distance between two picked points, and the new length as a typed length or the distance from the base to a picked point | Picked reference points in the typed form (it takes numbers) |
| Mirror | `draftbuilder.modify.mirror` (`MIRROR`, `MI`) | Across two points, keeping or erasing the source | The text reading-direction setting (text is refused by the foundation) |
| Stretch | `draftbuilder.modify.stretch` (`STRETCH`, `S`) | Entities inside the window move as a whole; lines, polylines and arcs that the window crosses change at the points inside it (an arc through its moved end, its other end and its midpoint). A dimension follows the geometry it refers to; its free points, its line and its text move when they are inside the window. A hatch follows its boundary; the vertices of a hatch without one move when they are inside the window. Locked entities that the window moves or crosses are refused with `draft.layer.locked`. A stretched arc that would turn the other way is refused (`db.cmd.stretch_unsupported`, reason `direction`). Finite inputs only | Splines, block references; circles and other crossed kinds are refused (`db.cmd.stretch_unsupported`) |
| Align | `draftbuilder.modify.align` (`ALIGN`, `AL`) | One, two or three pairs, a similarity (scale option); three pairs must agree | Three-dimensional alignment |
| Reference input | Reference input of rotate and scale | Typed reference values (angles, lengths); picked points as reference values in the prompt forms of rotate and scale | Picked points in the typed forms, which take numbers |
| Drag-and-drop editing | Drag-and-drop editing | Not built | Pointer gestures |
| Trim | `draftbuilder.modify.trim` (`TRIM`, `TR`) | Edges given or the visible objects (quick mode, read once per command); extended edges; several targets, each with its pick. The edges are the drawing as it was when the command started, so target order does not matter. A target that cannot be processed is rolled back and listed in `skipped` with its error code; the command fails with the first error only when no target changed. A split keeps the first part and creates the rest. The erase option (`erase`, prompt keyword `erase`) erases the listed objects in the same undo step; an object that is also a target is refused (`db.cmd.params_conflict`) | Three-dimensional projection; the Shift switch |
| Extend | `draftbuilder.modify.extend` (`EXTEND`, `EX`) | As trim: edges given or quick mode, extended edges, several targets with skipped ones listed, and the same erase option; the end nearest the pick is lengthened | Three-dimensional projection; the Shift switch |
| Lengthen | `draftbuilder.modify.lengthen` (`LENGTHEN`, `LEN`) | Segments, arcs and open polylines by delta, percentage or total, from the end nearest the pick. On a polyline delta changes the end segment (straight or arc); percent and total refer to the whole polyline's length, and the change of that length goes to the end segment (refused when it would shorten the segment past its start). The end vertex moves and the bulge follows; the other vertices and widths stay. An arc whose sweep would reach a full turn is refused (`db.cmd.value_invalid`); closed polylines are refused (`db.cmd.geometry_unsupported`); finite inputs only | Dynamic drag; the angle form; splines and ellipses |
| Break | `draftbuilder.modify.break` (`BREAK`, `BR`) | Two points (a circle breaks counterclockwise from the first point); one point (split). Points closer than the tolerance are one point and are refused; a point at an end of an open entity is refused (`db.cmd.pick_invalid`, nothing to break) | A circle split at one point becomes an arc (the circle is replaced); a break that needs the closed entity kept whole is not offered |
| Join | `draftbuilder.modify.join` (`JOIN`, `J`) | Entities that touch end to end, built from their oriented chain: pieces that run the same way merge into one segment, arcs on one circle that turn the same way merge into one arc (a full turn into a circle), any other chain becomes its exact polyline, so folds and overlaps keep their length. A single open polyline whose ends touch is closed. Entities that join with nothing are reported in `unjoined` | Helices and three-dimensional joins |
| Fillet | `draftbuilder.modify.fillet` (`FILLET`, `F`) | Two entities with picks, trimmed or kept; radius zero; parallel lines by the foundation's semicircle; the polyline form at every vertex; multiple mode (typed `more`, a list of further corner pairs with the same radius and trim, each read from the drawing as the earlier ones left it; prompt keyword `multiple` repeats the pairs until `end`) | The Shift pick |
| Chamfer | `draftbuilder.modify.chamfer` (`CHAMFER`, `CHA`) | Two entities with two distances (typed also: a distance and an angle); the polyline form | The prompt form of distance and angle; multiple mode; the method option |
| Blend | Blend | Not built | The foundation has no blend construction |
| Offset | `draftbuilder.modify.offset` (`OFFSET`, `O`) | A distance with a side point, or a through point; erase source. Polyline corners are mitered up to 4 offsets and beveled beyond that (named `MITER_LIMIT`). Rays and construction lines offset through their own parallel constructions. A side point on the entity is refused (`db.cmd.pick_invalid`), since it picks no side. The copies go on the source layer or, with `layer: current`, on the current layer. Multiple mode (`repeat`, prompt keyword `multiple`): each source makes that many offsets, each from the last result at the same distance; not with a through point | The remembered distance |
| Polyline edit | `draftbuilder.modify.pedit` (`PEDIT`) | Opens or closes the selected polylines (`action`: `close` adds the straight closing segment, or drops a last vertex that equals the first and closes with its segment; `open` removes the closing segment); closing a polyline of two vertices is refused (`db.cmd.value_invalid`); a polyline already in the wanted state is unchanged; other kinds are refused (`db.cmd.geometry_unsupported`) and nothing changes | Joining, uniform width, vertex insertion, moving, straightening, tangents and breaks, curve fitting and removal, linetype generation, conversion of lines |
| Spline edit | Spline edit (SPLINEDIT) | Not built | Fit and control vertex editing needs the vertex grips and the spline option prompts, which are not in the product yet |
| Reverse direction | `draftbuilder.modify.reverse` (`REVERSE`) | Lines swap their ends, polylines reverse their vertex order (bulges and widths turn with it), splines reverse their parameter, and their fit points with them; in place. Other kinds are refused (`db.cmd.geometry_unsupported`) and nothing changes | Helices (not in the model) |
| Rectangular array | `draftbuilder.modify.array_rect` (`ARRAYRECT`) | Rows and columns (each at least one, at most 10,000 items in all, checked at run time), spacings and an angle. The sources must not be referenced by an entity outside them (`db.cmd.array_dependent`) and must share one owner (`db.cmd.array_owner_mixed`); the array is created in that owner. Associative, as a block with the array inserting it | Independent objects; the prompt form of the angle is the default zero |
| Polar array | `draftbuilder.modify.array_polar` (`ARRAYPOLAR`) | Count (1 to 10,000), total angle and turning of items, with the same source rules as the rectangular array | Rows and levels; independent objects; the prompt form does not ask for the turning |
| Path array | `draftbuilder.modify.array_path` (`ARRAYPATH`) | A path entity (which must not be a source) with a count (1 to 10,000) or a spacing; alignment with the path; the source rules of the rectangular array | Divide and measure as separate prompts; the prompt form takes a count only |
| Array editing | Array editing (ARRAYEDIT) | Not built | Parameter, source and item editing needs the array grips and an edit prompt machine, which are not in the product yet |
| Array storage compatibility | Arrays are stored as the foundation stores them, with a block definition holding the items. The DXF save writes each item as a block reference (one `INSERT` per item, at the item's placement) and reports the array as approximated (`draft.dxf.array_approximated`): the counts, spacings, angles and paths are not written; the save result's `arrays_as_references` field counts them | Exploding an array is refused |
| Erase | `draftbuilder.modify.erase` (`ERASE`, `E`) | Erases entities on unlocked layers; an entity another entity refers to is refused (`db.cmd.erase_dependent`) unless that entity is erased too. The refusal is part of every erase: trim, break, join, offset, mirror and explode erase through the same check; undo restores the erased entities | Restore of erased block definitions and wblock objects (`OOPS` restores the entities of the last erase; see [Undo directives](#undo-directives)) |
| Explode | `draftbuilder.modify.explode` (`EXPLODE`, `X`) | Polylines without widths into lines and arcs; block references into their entities, placed by the reference (uniform scale, or a scale that differs only in sign). A by-block component takes the reference's effective value: the reference's own value, or, when the reference is by-layer, the value of the reference's layer, written explicitly because the component keeps its own layer. Layer-0 components take the reference's layer. The components keep their draw order, and a dimension or a hatch of the block follows the new entities as it followed those of the block. The attribute values that a reference shows become single-line texts with its layer and appearance; their width and slant come from the text style | Arrays, dimensions, hatches, text, tables, leaders and regions are refused with `db.cmd.explode_unsupported` |
| Property-controlled explode | Property-controlled explode | Not built | The appearance option of the components is not written yet (no command) |
| Duplicate removal | `draftbuilder.modify.overkill` (`OVERKILL`) | LINE entities that share owner, header (name, partition, flags), layer, color, linetype, linetype scale, lineweight, transparency, plot style, visibility, elevation, thickness and extrusion (draw order is not compared, since it differs between any two lines drawn in turn): duplicates, and overlapping, touching or chained collinear lines, merged within a tolerance (the default is the drawing's linear tolerance, or `tolerance`) by one sort-and-sweep per collinear group. The first line of a run keeps its identifier and takes the run's whole extent in its own direction, the others are erased, and a keeper whose geometry is already the extent is not rewritten; a merge that would erase a dependent is refused before any write; the result lists `changed` and `erased`. Other kinds in the selection are left unchanged. A locked line is refused; a line another entity refers to is refused (`db.cmd.erase_dependent`) | Arcs, circles and polyline segments; the ignore-properties and break-polyline options |
| Flatten | `draftbuilder.modify.flatten` (`FLATTEN`) | Sets the elevation and thickness of the selected entities to zero. Curves are two-dimensional in the model, so no projection is needed. An entity whose extrusion is not +Z is refused (`db.cmd.geometry_unsupported`) before any change | Hidden-line conversion of three-dimensional objects |
| Change | `draftbuilder.modify.change` (identifier only: the typed name `CHANGE` is the property change command) | A line's endpoint nearer the pick point is moved to the change point; a circle's radius becomes the distance from its center to the change point. A result at or below the linear tolerance is refused (`db.cmd.value_invalid`). In place | Text insertion and content; block base points; arcs |
| Geometry cleanup | Geometry cleanup | Phase 2 | Phase 2 |
| Draw order | `draftbuilder.modify.draw_order` (`DRAWORDER`) | Moves the selected entities to the front or back of their space's draw order, or directly above or below a reference entity of that space; the foundation's placement rule decides the keys, and the changed keys are saved with the drawing. Renumbering may change the keys of other entities of the space, including entities on a locked layer; only their keys change, never their geometry | Bulk placement of kinds (all text, dimensions and leaders to the front; all hatches to the back) |

A copy keeps the stored values of its source: its layer, its appearance and the fields of its kind. A block
reference keeps its block definition and its attribute values (the attributes are values of the reference,
not separate entities), so the copy inserts the same definition. A dimension copied with its geometry refers
to the copied geometry. A dimension that is copied, moved, rotated or scaled without an entity it refers to
lets go of it: the point stays where it was taken and no longer follows. A hatch follows the same
rule: with all of its boundary it refers to the copies, without it keeps the shape it has and follows
nothing. Another kind that refers to an entity (a path array) is refused with `db.cmd.copy_associated`, because the copy
would keep pointing at the source's entities.

Replace or create, per command. The rule for the pieces of a changed geometry: the first piece of the
source's own kind keeps the identifier and handle and replaces the geometry in place; every other piece is
created. When no piece has the source's kind, the source is replaced by new entities and erased. A created
piece of the source's kind keeps every stored field of the source except its geometry (a polyline keeps its
pattern flag and vertices' widths); a piece of another kind takes the common fields (layer and appearance).
A created piece belongs to the source's owner (its space or block) and takes a draw order just after the
source's. Erasing an entity that another entity refers to is refused wherever it happens (`db.cmd.erase_dependent`).

| Command | Rule |
|---|---|
| MOVE, ROTATE, SCALE, ALIGN, STRETCH, LENGTHEN | In place; the identifiers stay |
| COPY, ROTATE/SCALE with copy, MIRROR | Copies are created; the sources stay (MIRROR with erase: the sources are erased) |
| TRIM, EXTEND | In place for the first piece of the source's kind; the other pieces are created beside the source; a trimmed-away entity is erased; objects of the erase option are erased in the same command. Other targets of the same command are processed on the drawing as it was at the start |
| BREAK | The first piece of the source's kind keeps the identifier; the other pieces are created beside the source; a circle that breaks becomes an arc: the circle is replaced (refused if another entity refers to it) |
| FILLET, CHAMFER | The joint is created; the inputs are trimmed in place (kept with the trim option off); polyline forms in place |
| OFFSET | Copies are created; the sources are erased with the erase option |
| JOIN | The member of the chain with the lowest position in the selection keeps the identifier when the result has its kind (otherwise the result is a new entity); the other members are erased |
| EXPLODE | Components are created; the source is erased |
| ERASE | Entities are erased |
| ARRAY_RECT, ARRAY_POLAR, ARRAY_PATH | The sources move into a new anonymous block definition, and the array is created in the sources' owner |
| REVERSE, PEDIT, CHANGE, FLATTEN | In place; the identifiers stay |
| OVERKILL | The first line of the selection keeps its identifier and takes the merged geometry; the other lines are erased |
| DRAWORDER | Draw-order keys change; the geometry does not. Renumbering may change the keys of other entities of the space, including those on a locked layer; only the key changes |

Known limits of the family: a command does not update dependent entities the foundation does not
regenerate; the prompt forms ask the points and values listed above, and the typed forms take the rest.
The foundation gaps the family meets: the entity delete (`core.draft.entity.delete`)
is not callable from a product command, so the product's erase applies the transaction's delete rules itself and
refuses dependents that are not erased; the foundation's transform is a uniform scale and a mirror, so a
block reference with a non-uniform scale cannot be exploded.
### Text commands (Phase-1 rows of DB-TEXT)

The text commands are the `draftbuilder.text.*` family in `draftbuilder-commands`, one module per command
under `text/`. The entities, the styles and the layout are the foundation's. Each command has a typed form
and a prompt machine that ends in the same invocation. The prompt forms read the text at the command line,
one line at a time: an empty line ends it, and spaces around a line are dropped. A text names its style;
without one it takes the built-in font and a height of 2.5. A height beside a style with a fixed height is
refused (`db.cmd.value_invalid`), and an unknown style is `db.cmd.text_style_unknown`.

| Capability ([rows of 08-text-tables-fields](../product/capabilities/08-text-tables-fields.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Single-line text | `draftbuilder.text.line` (`TEXT`, `DTEXT`) | One entity per line, each five thirds of the height below the last, across the rotation; height, rotation, style; twelve justifications (baseline left, center, right and the nine points of the text box) | Typing in place; fit and aligned justification (the foundation has no such alignment) |
| Control codes | Control codes | Not built | Codes typed in a text are kept as characters; the decoder belongs to the DXF mapping of the foundation and is not public |
| Paragraph text | `draftbuilder.text.paragraph` (`MTEXT`) | A paragraph per line, wrapped to a width; nine attachment points; height, rotation (typed form), style; the prompt form takes width and place from two corners, and the last height unless the height option sets one | The in-place editor; a fixed box height; an empty paragraph in the prompt form |
| Character and paragraph formatting | Formatting | Not built | The foundation stores it (`core.draft.rich_text.set`); the DXF mapping of the foundation drops it with a loss item on open and on save |
| Edit text | `draftbuilder.text.edit` (`TEXTEDIT`) | One line for a single-line text, a line per paragraph for a paragraph text. A paragraph whose text stays keeps its runs; a changed one keeps the paragraph format and the character format of its first run. Fields in changed text are dropped | The in-place editor; attribute definitions and dimension text. The text of a multi-leader is replaced as a whole |
| Text styles | `draftbuilder.text.style` (`STYLE`) | Creates a style, or changes the values given of the style with the name: font, fixed height, width factor, oblique angle, backwards, upside down (the last two in the typed form) | A current style; the vertical flag (the foundation stores it and does not apply it); the annotation flag |
| Find and replace | `draftbuilder.text.find` (`FIND`) | Finds a text in texts, paragraph texts, attribute values, dimension texts, multi-leaders and the text cells of tables of the current space, the whole drawing or given objects, with case and whole-word choices, selects the objects and replaces in one undo step. An object on a locked layer and a text that would be empty stay as they are and are named | Numbers and formulas of a table; wildcards; a text that spans two formats of a paragraph; a list with zoom |

Tests: `crates/draftbuilder-commands/tests/text.rs`.

### Dimension commands (Phase-1 rows of DB-DIM)

The dimension commands are the `draftbuilder.dimension.*` family in `draftbuilder-commands`, one module per
kind under `dimension/`. The entity, its measurement, its drawing and its styles are the foundation's. A point
given on a key point of an entity of the model space (the end, middle, center or quadrant of a curve, a
vertex or segment middle of a polyline, a point entity) refers to that entity, the topmost one when several
have a key point there, so the dimension follows it. Each command takes a dimension style by name; the prompt
forms use the last style set with `DIMSTYLE`. A dimension that measures nothing is refused
(`draft.dimension.degenerate`), and an unknown style is `db.cmd.dimension_style_unknown`.

| Capability ([rows of 09-dimensions-leaders](../product/capabilities/09-dimensions-leaders.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Linear and rotated | `draftbuilder.dimension.linear` (`DIMLINEAR`, `DLI`) | Two points, or the ends of a line or an arc; horizontal, vertical or along an angle. Without a direction the side of the points on which the line lies decides; the text, with `<>` for the measured value | Paragraph text; the angle of the text |
| Aligned | `draftbuilder.dimension.aligned` (`DIMALIGNED`, `DAL`) | Two points, or the ends of a line or an arc | As above |
| Angular | `draftbuilder.dimension.angular` (`DIMANGULAR`, `DAN`) | Two lines, an arc, or a vertex and two points; the position of the dimension arc chooses the angle | The angle of two points of a circle picked on it |
| Radius and diameter | `draftbuilder.dimension.radius` (`DIMRADIUS`, `DRA`), `draftbuilder.dimension.diameter` (`DIMDIAMETER`, `DDI`) | A circle or an arc; the dimension meets the curve toward its text | Jogged radius; center marks |
| Baseline and continued | `draftbuilder.dimension.baseline` (`DIMBASELINE`, `DBA`), `draftbuilder.dimension.continue` (`DIMCONTINUE`, `DCO`) | From a linear or an aligned dimension, the last one by default, any number of points in one undo step; baseline lines lie four text heights of the style apart unless a spacing is given | Chains of angular dimensions; evening out existing chains |
| Dimension styles | `draftbuilder.dimension.style` (`DIMSTYLE`, `D`, `DST`) | Creates a style, or changes the values given of the style with the name: overall scale, text height, text gap, arrow size, extension line gap and length, measurement scale, decimals (the prompt form takes the scale, text height, arrow size and decimals). A new style `Standard` takes the dimensions that name no style, as a saved file does | The other values of the foundation's style, which the DXF mapping does not keep; sub-styles; overrides; a style manager panel |
| Ordinate | `draftbuilder.dimension.ordinate` (`DIMORDINATE`, `DOR`) | The X or the Y distance of a point from the origin of the current coordinate system, or from a given origin; without a choice the direction of the leader decides | A turned coordinate system is refused (`db.cmd.dimension_ordinate_rotated`): the foundation measures along the axes of the world |
| Arc length | `draftbuilder.dimension.arc_length` (`DIMARC`, `DAR`) | An arc, whose changes the dimension follows, or the arc of a polyline nearest to the dimension line, at fixed points | A part of an arc; the arc symbol and a leader. In a DXF file it is an angular dimension with a marker of its own, so other applications show an angle |

Limits: a dimension cannot be mirrored or put in an array; a line that a dimension refers to is erased only
together with the dimension.

Tests: `crates/draftbuilder-commands/tests/dimension.rs`.

### Multi-leader commands (Phase-1 rows of DB-DIM)

The commands are in `leader.rs` of `draftbuilder-commands`; the entity, its style and its drawing are the
foundation's. The sizes of a multi-leader are those of its style. The content is on the side of the landing
point that the arrows are not. The prompt forms use the last style set or named; a style name that the drawing
does not have is `db.cmd.style_unknown`.

| Command (typed name) | Built | Not built |
|---|---|---|
| `draftbuilder.leader.create` (`MLEADER`, `MLD`) | A text of one or more lines, or a block at a scale; one or more lines with corners (the prompt form makes one straight line) | Spline lines; text wrapped to a width; attribute values of the block |
| `draftbuilder.leader.edit` (`MLEADEREDIT`, `MLE`) | Adds lines, and removes the line whose arrow is nearest to a point; the last line stays | Aligning and collecting several multi-leaders |
| `draftbuilder.leader.style` (`MLEADERSTYLE`, `MLS`) | Creates a style, or changes the values given of the style with the name: text style and height, arrowhead and its size, length of the landing, gap (the prompt form takes the height and the two lengths) | A style manager panel; overrides of one multi-leader |

`TEXTEDIT` replaces the text, `FIND` searches it, `OBJECTSCALE` makes the object annotative, and the grips move
an arrow, a corner or the content alone.

Tests: `crates/draftbuilder-commands/tests/leader.rs`.

### Table commands (Phase-1 rows of DB-TEXT)

The commands are in `table/` of `draftbuilder-commands`; the entity, its formulas and its drawing are the
foundation's. A cell is named by its column and row, such as `B3`. What is typed into a cell is a formula after
`=`, a number when it reads as a plain number, else a text; a text after `'` stays a text. In the window a cell
is chosen by a click in it. A formula takes the functions of the expression language of the foundation, with
`SUM`, `AVERAGE` and `COUNT` over cells and ranges such as `B2:B9`. A range is kept as the list of its cells.
Formulas follow inserted and deleted rows and columns: one inserted inside a range joins it, and one whose cell
a calculation needs is not deleted. An empty cell counts as zero.

| Command (typed name) | Built | Not built |
|---|---|---|
| `draftbuilder.table.create` (`TABLE`, `TB`) | Columns and data rows, with a merged title row and a header row unless left out; contents, sizes, rotation and style | A table linked to a file or made from the properties of objects |
| `draftbuilder.table.edit` (`TABLEDIT`) | Writes texts, numbers, formulas and blocks into any number of cells in one undo step | Typing in place; the format of one cell; text of more than one line in a cell after a DXF round trip |
| `draftbuilder.table.modify` (`TABLEMODIFY`, `TM`) | Inserts and deletes a row or a column, merges and separates cells, sets the height of a row or the width of a column | Dragging the borders; breaking a table into parts by a command |
| `draftbuilder.table.style` (`TABLESTYLE`, `TS`) | Creates a style, or changes the values given of the style with the name: cell margin, and for title, header and data rows the text style and height, alignment, borders and decimals (the prompt form takes the heights and the margin) | Fill colors; a style manager panel |

Exploding a table or a multi-leader and writing a table to a file are not built.

Tests: `crates/draftbuilder-commands/tests/table.rs`.

### Clipboard commands (DB-MOD-034, DB-MOD-035)

The clipboard commands are the `draftbuilder.clipboard.*` family in `clipboard.rs`; `transplant.rs` copies
the entities with the layers, styles, patterns and blocks they use.

| Capability ([rows of 06-modify-2d](../product/capabilities/06-modify-2d.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Copy and cut | `draftbuilder.clipboard.copy` (`COPYCLIP`), `copy_base` (`COPYBASE`), `cut` (`CUTCLIP`) | Entities of the current space, with the lower left corner of their box or a given base point. The content is a snapshot: later changes of the source do not reach it | Paste into another running application: the content lives in the process |
| Paste | `draftbuilder.clipboard.paste` (`PASTECLIP`), `paste_original` (`PASTEORIG`), `paste_block` (`PASTEBLOCK`) | Into the current space of any open drawing, at a point, at the original coordinates, or as one reference of a new block `Pasted N`. Lengths follow the units of the two spaces. A definition whose name the drawing has is not copied; the result lists in `kept` the names that differ. A dimension or hatch follows the pasted entities, and is free where they did not come along | A drag image of the content; the report of `kept` in the window; a paragraph text between spaces of different units |

In the window, the keys C, X and V with the command key run `COPYCLIP`, `CUTCLIP` and `PASTECLIP` while no
command waits and the pointer is over the drawing.

Tests: `crates/draftbuilder-commands/tests/clipboard.rs`.

### Block commands (Phase-1 rows of DB-BLOCK)

The block commands are the `draftbuilder.block.*` family in `draftbuilder-commands`, one module per command
under `block/`. Definitions, references, inherited properties and the refusal of a block that holds itself
(`draft.block.cycle`) are the foundation's. Names compare without regard to case.

| Capability ([rows of 11-blocks-attributes](../product/capabilities/11-blocks-attributes.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Define block | `draftbuilder.block.define` (`BLOCK`, `B`) | A definition of entities of the model space, which become a reference, stay or are deleted; a base point and a description. With `redefine` a block with the name gets the new content and base point, and every reference follows in the same undo step; without it the name is refused (`db.cmd.block_exists`) | Annotative, uniform scale and explode flags; units; hyperlinks |
| Insert block | `draftbuilder.block.insert` (`INSERT`, `I`) | References of a block at any number of points, with a scale per axis (negative mirrors) and a rotation; attribute values of a block that has them, by tag. The prompt form takes one scale for both axes, offers the block used last, and asks for each attribute value that is neither constant nor preset | A grid as one object; a panel with previews; exploding on insertion |
| Attribute definition | `draftbuilder.block.attribute_define` (`ATTDEF`, `ATT`) | An attribute of a block, given where a reference shows it: tag, question, default, justification point, height, rotation, alignment, text style, and the modes constant, invisible and preset. A tag that the block has is replaced; every reference gets the default for a new tag in the same undo step | Fields in the default; the verify and locked modes; a value of several lines; the modes and the alignment in the prompt form; removing and reordering |
| Edit attribute values | `draftbuilder.block.attribute_edit` (`ATTEDIT`, `ATE`) | New values by tag for any number of references; the prompt form takes one reference and offers its values | A panel; editing in place; filters by block, tag and value; the format of a single reference |
| Synchronize references | `draftbuilder.block.attribute_sync` (`ATTSYNC`) | Every reference of a block gets the attributes of the definition; values of tags that remain are kept | |
| Insert a drawing file | `draftbuilder.block.insert_file` (`INSERTFILE`) | The model space of a DXF or DWG file as a block with the name of the file or a given one, and references of it as with `INSERT`. The base point is `$INSBASE`, lengths follow the units of the file and the drawing, and attribute definitions in the model space become attributes of the block. Layers, styles and nested blocks come along; the drawing's own definition holds for a name it has, and `kept` lists the names that differ. A block with the name is used without reading the file, or gets the content of the file with `redefine`; the prompt form asks. A name that a block of the file has is refused (`db.cmd.block_in_file`) | Paper space of the file; asking for attribute values in the prompt form |
| Write a block | `draftbuilder.block.write` (`WBLOCK`, `W`) | A block, objects of the current space with a base point, or the whole drawing in a DXF file with a fingerprint of its own. A part takes only the definitions it uses. The base point is written as `$INSBASE` and the content keeps its coordinates; attribute definitions are written to the model space | DWG; other units; leaving out unused definitions of a whole drawing. `OPEN` does not read attribute definitions of a model space |
| Edit in place, count, replace | Not built | None | |

A dimension or a hatch goes into the block with the entities it refers to and follows them there. When only
one side goes in, the dimension or hatch is freed and keeps its shape. A path array is refused.

A redefined block keeps its attributes at their place from the base point. `EXPLODE` turns the attribute
values that a reference shows into single-line texts.

Tests: `crates/draftbuilder-commands/tests/block.rs` and `block_file.rs`.

### DWG copies

`draftbuilder.drawing.export_dwg` (`DWGOUT`) writes the whole drawing to a new DWG file (`dwg.rs`, the only
place that writes DWG; [ADR-0010](../adr/0010-dwg-copies-through-a-wrapped-library.md)).

- The name must end in `.dwg` (`db.cmd.name_not_dwg`) and the file must not exist (`db.cmd.target_exists`).
  The version is 2000, 2004, 2007, 2010, 2013 or 2018, the default. The copy has a fingerprint of its own;
  the open drawing, its file and its handles do not change.
- `arc-io-dwg` reads the written file again and compares it with the drawing before it reaches the disk
  ([arc-io](https://github.com/ACKaraca/arc-core/blob/main/docs/crates/arc-io.md#dwg-reading-as-implemented)).
  `missing` and `changed` count, by type, the objects that the copy lacks or holds with other values; the
  window lists them in the history, or says that every object is there. A curve keeps its shape, but not the
  points it was drawn through (`curves_without_fit_points`). The loss report has the details, also
  of records without a drawing of their own.
- A drawing whose own objects cannot be exported is refused as with a save
  (`db.cmd.export_drops_objects`).

Not built: writing to an existing file, password protection, and `--save` of a DWG file in a folder run.

### Comparison (first rows of DB-COLLAB)

`draftbuilder.drawing.compare` (`COMPARE`) tells what the open drawing has that a DXF or DWG file, such as an
earlier copy of it, does not have, and the other way round. It changes neither (`compare.rs`).

- The model spaces are compared, and the layouts with the same name. Objects are matched by their handle when
  both drawings carry the same fingerprint, the rest by their shape within `tolerance` (drawing units).
- The result counts the added, removed, modified and unchanged objects and lists at most 2000 differences. A
  modified object names each property that differs with the old and the new value; `geometry` stands for its
  shape and has no values. With `outlines` each difference holds the paths that draw it.
- Shapes come from the display lists, so a reference counts as modified when its block draws something else.
  What a file may state in another way is no difference: the order of the pieces of a table or hatch, the
  lines of a pattern at their final size, a missing style for `Standard`, the folder of an image.
- The window draws added objects in the accent color, modified ones in the warning color, and in the error
  color what only the file has, where straight pieces are dashed. The colors go away with Escape and as
  soon as the drawing changes.

Not built: types, layers and properties to ignore, moving from difference to difference, revision clouds,
export, applying single differences and the comparison in the command-line application. The draw order, layout
viewports and the definitions of layers and styles are not compared, and drawings in different units are
compared by their numbers.

### External references (Phase-1 rows of DB-XREF)

| Capability ([rows of 12-references-underlays](../product/capabilities/12-references-underlays.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Attach a drawing | `draftbuilder.xref.attach` (`XATTACH`, `XA`) | The model space of a DXF or DWG file, shown at any number of points with a scale per axis and a rotation, from its `$INSBASE` and in the unit of this drawing. A file that is attached already gets another placement. As an overlay it is not shown in a drawing that references this one | A choice of the path type |
| List and change references | `draftbuilder.xref.manage` (`XREF`, `XR`) | The name, path, found file, state (loaded, changed, unloaded, not found, unreadable) and number of placements of every reference; reload, unload, detach, bind and a new path, each for the named references or all, in one undo step | A panel; opening a referenced drawing; a notification when a file changes; search folders |
| Clip | Not built | A clip boundary of a DXF file is not read | |

A reference is an `arc-doc` link object with the path and a placed reference of `arc-draft`; the drawing
holds none of the content of the other file. `links::of` finds and reads the files the first time a snapshot is
drawn, picked, snapped to or plotted, and keeps them until a reload. A path is tried from the folder of the
drawing, then the file name in that folder. References in referenced drawings are followed, a cycle once.

Files are read through the read roots of the session that opened the drawing or attached the reference. The
window opens a drawing for a person, so its references may be in any local folder. A path to another machine
is never followed. A package (`.draftb`) says nothing about who may read, so its references show after `XREF`
with reload.

A save writes the references as external reference blocks. An attached file in the folder of the drawing or
beside it gets a relative path; a path that came with the drawing stays as it was. A bound reference
becomes a block with the name of the reference, by the rules of `INSERTFILE`: the drawing's own definition
holds for a layer, style or block name it has.

The layers of a referenced drawing are shown as they are there and cannot be switched here.

Tests: `crates/draftbuilder-commands/tests/xref.rs`.

### Images (Phase-1 rows of DB-XREF)

| Capability ([rows of 12-references-underlays](../product/capabilities/12-references-underlays.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Attach an image | `draftbuilder.image.attach` (`IMAGEATTACH`, `IAT`) | A PNG, JPEG, TIFF or BMP file, shown at any number of points with a scale per axis and a rotation. With the scale 1 it has its size at 96 pixels per inch | The resolution that a file states; world files |
| Clip an image | `draftbuilder.image.clip` (`IMAGECLIP`, `ICL`) | A rectangle, a polygon, or the whole image again. A corner outside the image moves to its edge | An inverted clip |
| Adjust an image | `draftbuilder.image.adjust` (`IMAGEADJUST`, `IAD`) | Brightness, contrast, fade and transparent pixels | |
| Frames | `draftbuilder.image.frame` (`IMAGEFRAME`) | Frames shown or hidden, one setting for the drawing | Frames on screen but not on paper |

The drawing holds the path of the file, never its pixels. `image::of` finds and reads the files when a
snapshot is drawn or plotted, and keeps the pixels while the file stays as it was. A path is tried like the
path of an external reference, with the read roots of the session that opened the drawing, then in the folders
of the drawings it references. A file that a command attached may be read again by that drawing. An image that
is not found shows its frame. An image of more than 100 million pixels is refused. After a file changed,
`XREF` with reload for all references draws the images again.

A save writes the path by the rules of external references. A copy into another drawing carries the full path.

An image is picked by its edge. Its corners move it as a whole, `STRETCH` moves it when its corner is in the
window, and the commands that edit curves refuse it.

Tests: `crates/draftbuilder-commands/tests/image.rs`.

### Hatch commands (Phase-1 rows of DB-HATCH)

The hatch commands are the `draftbuilder.hatch.*` family in `draftbuilder-commands`, one module per command
under `hatch/`. The entity, the tracing of areas, the patterns and their drawing are the foundation's. A
hatch refers only to the entities that bound its area, so other entities change and are erased without it.
When these entities are closed by themselves the hatch follows them anywhere; when they only enclose the area
together, it also keeps the picked point and fills the area around that point.

| Capability ([rows of 10-hatch-fill](../product/capabilities/10-hatch-fill.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Hatch | `draftbuilder.hatch.create` (`HATCH`, `H`, `BH`) | The areas around points, each a hatch of its own, or the areas inside closed objects as one hatch; bounded by visible lines, arcs, circles, ellipses and polylines of the model space. A solid fill, a pattern by name (of the drawing, then of the built-in library), or parallel or crossed lines at a distance; scale, angle, origin; every second nested area, the outermost one, or everything; with or without association; behind or in front of the boundary, or at the back or front of the draw order. The prompt form offers the pattern, scale and angle used last | Gap tolerance; splines and block content as boundaries; text as islands; gradients; background color; a live preview |
| Edit hatch | `draftbuilder.hatch.edit` (`HATCHEDIT`, `HE`) | The fill, scale, angle, origin and nested areas of any number of hatches; freeing them from their boundary with the shape they have | Adding and removing boundaries; making a boundary again; matching the properties of a hatch; a panel |
| Pattern files | `draftbuilder.hatch.load_patterns` (`HATCHLOAD`) | The patterns of a PAT file up to 4 MiB. A name the drawing has already is kept as it is and listed in `kept`; a line that is not in the format refuses the file with `db.cmd.pattern_file_invalid` and its number (`line`) | Pattern management; the text is read as UTF-8, so accents of files in a code page are replaced |

Limits: a hatch with a pattern cannot be mirrored; an entity that a hatch refers to is erased only together
with the hatch; while the boundary of a hatch encloses nothing, the hatch is not drawn, and a save writes the
loops it was made with.

Tests: `crates/draftbuilder-commands/tests/hatch.rs`.

### Plotting (Phase-1 rows of DB-PLOT)

The modules `layout`, `page_setup`, `plot_style`, `annotation` and `plot` of `draftbuilder-commands`. Layouts, viewports, the page and the writers
are the foundation's (`arc-draft`, `arc-io-pdf`); a save to DXF keeps layouts and viewports. PLOT changes
nothing in the document and makes no undo step; the file replaces an older one only when it is complete.

Commands draw, select, snap and measure in the current space: the model space, or the layout that `LAYOUT`
with `set` or a click on its tab made current. The choice is stored in the document as a change of its
own, so undo returns to the space a change was made in; a DXF file does not carry it and opens in the model
space. The window (`draftbuilder-ui`) draws the current space only. A layout is drawn as a sheet: the edge
of the paper in the background color, the margins, and each viewport with its frame and what it shows. The
window keeps the view of each space while the drawing is open.

| Capability ([rows of 14-layouts-plotting](../product/capabilities/14-layouts-plotting.md)) | Command (typed name) | Built | Not built |
|---|---|---|---|
| Layouts | `draftbuilder.layout.edit` (`LAYOUT`, `LO`) | `operation`: `new` makes an empty sheet in millimeters on A4 to A0 across or upright with 10 mm margins, `rename` and `delete` take a layout by name, and `set` makes one the current space (`Model` for the model space); a deleted layout takes its viewports and what is drawn on it along. Names are unique without regard to case, and `Model` is refused. The strip below the drawing has a tab for the model space and each layout, in the order of the opened file and then as they were made; a DXF file is saved with its own layouts first and the new ones by name | A menu on the tabs; a coordinate system, grid and snap of its own for each space; working in the model space through a viewport; copying, reordering and layouts of a template |
| Page setups | `draftbuilder.layout.page_setup` (`PAGESETUP`) | Changes the paper (A4 to A0), the orientation, one margin for every edge in millimeters, the plotted part of the sheet (inside the margins, everything drawn, or between two corners) the scale and the plot style table of one layout; what is not given stays as it is. DXF keeps the settings | Setups with a name of their own, for more than one layout or from another drawing; other paper sizes; a margin for each edge |
| Color-dependent plot styles | `draftbuilder.plot.style` (`PLOTSTYLE`) | A table of the drawing that gives the objects of an index color their color, lineweight, ink in percent, line ends and corners on paper. One run sets one style for any number of index colors, or for all of them; what it leaves out is the object's own. `PAGESETUP` gives a layout a table, and `PLOT` takes one for the model space. The package of the drawing keeps the tables. A DXF file carries them as [records of its own](interoperability.md#plot-style-tables-in-dxf), and the plot of a layout whose table is missing says so in its report | CTB and STB files; named styles for layers and objects; a linetype of the style; a table editor; colors on paper for true colors |
| Annotative objects, current annotation scale, object scales | `draftbuilder.annotation.scale` (`OBJECTSCALE`) | Texts, paragraph texts, dimensions and multi-leaders can be annotative: their sizes are then sizes on paper, in drawing units, and they are shown only at the scales they have. The command adds and removes scales, each as the N of 1:N, and makes objects annotative or not; a text keeps the size it has at the current scale, and the last scale of an object cannot be removed. The setting `annotation.scale.current` is the scale of the model space, for the window, selections and plots; with `annotation.new_objects`, new texts and dimensions are annotative at the current scale. A viewport shows the scale it is made with; a fitted one shows the current scale. A DXF file carries the scales as [a record of its own](interoperability.md#annotation-scales-in-dxf) | Hatches, blocks and tables; a place of its own for each scale by a command; showing every scale at once; adding the current scale to every object when it changes; object snap finds points of scales that are not shown; `annotation.new_objects` in a DXF file |
| Create viewports, viewport scale | `draftbuilder.viewport.create` (`MVIEW`, `MV`) | A rectangle on the sheet (`sheet`; the area inside the margins when absent) that shows a window of the model space, or everything drawn, at 1:N or fitted. The prompt form fills the sheet, or places the viewport between two corners when a layout is current | Polygonal viewports and arrangements; locking, clipping and changing a viewport by typed commands |
| Plot preview | `draftbuilder.plot.preview` (`PREVIEW`, `PRE`) | Brings the preview panel to the front, which draws the page with the renderer of image plots and follows the drawing and the current space. The panel chooses the space, and for the model space the paper, orientation and scale; its button plots that page to a file. The command answers with the size of the page, whether the drawing is cut off and whether the plot style table is missing | Zooming into the preview; the plotted window and the plot style table of the model space |
| Plot, PDF output, SVG and raster output | `draftbuilder.plot.file` (`PLOT`, `PRINT`) | One page of a `.pdf` or `.svg` file, or a `.png` or `.tif` image of it at `dpi` pixels per inch (300 when absent, up to 150 million pixels). A layout, by name, with its own paper, margins, plotted area and scale; several layouts (`layouts`), each on a page of its own with a bookmark, in one `.pdf` file; or the model space, everything drawn or the part between two corners, on A4 to A0 across or upright, at 1:N or fitted to the page, centered inside 10 mm margins. Lineweights and plottable layers hold, and white objects plot black. `cropped` tells that the area of the model space at the scale does not fit the page. The prompt form asks for every setting, and offers every layout in the order they were made | Other paper sizes and margins; JPEG output, and the resolution in a PNG file; asking for `dpi` in the prompt form; plotting in the background; text that can be searched |
| Publishing | `draftbuilder.plot.publish` (`PUBLISH`) | The sheets of up to 1000 drawings in one `.pdf` file of at most 256 pages, each page with a bookmark. `sheets` names files or folders and, when wanted, the layouts of each. A folder gives its drawings in the order of their names, 2 before 10, without the DWG file that has a DXF file of the same name beside it, and without its own folders. A drawing gives its layouts that hold something with their own page settings, or its model space fitted to an A4 page when none does. Files are read as they were saved, also that of the open drawing. What cannot be read or drawn is in `failed` and does not stop the rest; `references_missing` counts external references that are not on the pages. The prompt form takes the folder of the open drawing for Enter | One file per sheet, page setups for the run, plot stamps, and publishing in the background |
| Sheet sets | `draftbuilder.sheet_set.create` (`NEWSHEETSET`), `.open` (`SHEETSET`), `.edit`, `.table` (`SHEETLIST`) | An `.arcsheets` file ([format](sheet-set-format.md)) with the sheets of a project. `create` imports the layouts of drawings or folders as sheets numbered from 1. `edit` adds, changes, numbers, moves and removes sheets and sets properties, one operation for each run, and writes the file as one step. `table` draws a table with the chosen columns. `draftbuilder.plot.publish` takes a sheet set as a `drawing`, with a `subset` when wanted: the pages follow the set and the bookmarks are numbers and titles. The window shows the set that was opened last in a panel that runs `edit`. These commands change files, so undo does not take them back; a drawing is never changed except by `table` | Sheet views, callouts, resource drawings, templates, properties as fields in title blocks, properties in the panel, a table that follows the set, packaging, and locking against a second user |

Tests: `annotation.rs`, `layout.rs`, `plot.rs` and `plot_style.rs` in `crates/draftbuilder-commands/tests`.

### Settings, precision and inquiry

The settings table (`draftbuilder-commands`, `settings`) lists each setting with its product name,
compatibility name, type and range, scope, default, DXF header variable and catalog description.
Drawing-scoped values are rows of the document, so a change is one undoable transaction and the
package keeps them. Session-scoped values (`command.echo`, `snap.object.on`, `snap.override.typed_first`
and `snap.aperture`) are kept in the foundation's session settings under the product's namespace, as
`draftbuilder.<setting name>` (for example `draftbuilder.snap.aperture`). Each session has its own values:
two sessions of one document do not see each other's (`tests/review_settings.rs`). A session-scope write
changes no document state, creates no undo step and takes effect when its command succeeds (checked by
`tests/review_settings.rs`). Profiles are not built.

Remembered defaults (DB-CMD-004, `settings::remember`) are session keys in the same namespace that are not
rows of the settings table, since they are a command's memory and not user settings: `draftbuilder.remembered.`
followed by the offset distance, fillet radius, the two chamfer distances, polygon sides, circle radius, rotate
angle, scale factor, text height and text rotation. A command stores the value it ran with, in SI units (meters, radians or a number), only
when it succeeds, through `Context::set_setting`; a full store is ignored, so a stored value never fails a
command. The prompt that asks the parameter offers the value as its default when one of its accepted kinds
admits it (within the kind's bounds, whole for an integer). The foundation's `PromptStep::with_remembered_default`
belongs to a `PromptSequence`, which these commands do not use, so the product applies the same rule to the
prompts it builds by hand. Tests: `crates/draftbuilder-commands/tests/remembered_defaults.rs`.

Header variables, read on open (`settings::header::load_header`) and written on save
(`settings::header::header_values`). The product reads and writes its own settings and the current
coordinate system. The other header variables of a file are kept by the foundation's export, in their
order, as the file has them (`arc-draft-dxf`). The product's settings replace a stored variable of the
same name without regard to case, so each name is written once and the setting wins. The foundation omits
these variables, and the save's loss report lists each omission (`draft.dxf.header_derived_omitted`,
`draft.dxf.header_handle_omitted`, `draft.dxf.header_name_omitted`, `draft.dxf.header_value_omitted`):
the derived variables (`$EXTMIN`, `$EXTMAX`, `$PEXTMIN`, `$PEXTMAX`, `$TDUPDATE`, `$TDUUPDATE`,
`$TDINDWG`, `$TDUSRTIMER`), the variables holding a handle (group codes 5, 105, 320 to 369, 390 to 399,
480 and 481), the names that refer to no written entry (for example a named UCS or `$CMLSTYLE`), and the
values the writer refuses. The code page is omitted as well. The open report no longer counts header
variables. A setting is written only when it has a
stored row, which is a value the user set or the file gave, so a default the file never had is not
written. On open a value the setting cannot take is ignored and counted in `db.io.header_value_ignored`;
a number outside its range is set to the nearest bound and counted in `db.io.header_value_clamped`; a
frozen or missing current layer falls back to layer 0 and is counted in `db.io.current_layer_fallback`.
Angle values (`$ANGBASE`, `$SNAPANG`) are degrees in the file and radians in
the setting; they are converted on read and write. When the file's unit differs from the drawing's unit, the lengths and points read from the header are
scaled by the file's unit over the drawing's (`settings::header::scaled`): the drawing limits, the snap
spacing and base, the grid spacing, a positive point size and the origin of the current coordinate system.
The table marks each setting as a length, a point or neither (`settings::Quantity`). The current layer is
written by its name from the
layer the drawing resolves (layer 0 when the stored one is gone). The current linetype is stored by
identifier, like the layer; `ByLayer`, `ByBlock` and `Continuous` are stored by name. The current
lineweight takes the standard values only (`settings::STANDARD_LINEWEIGHTS`). A list of additional polar
angles takes at most `arc_draft::snap::MAX_POLAR_ANGLES` values.

Layers: the current layer cannot be deleted, merged away or frozen (`db.cmd.current_layer`), and purge
keeps it and the current linetype whatever their names. Creation on a locked current layer is allowed,
as the foundation allows it; the new entities are on a locked layer, so they cannot be edited. The current layer is never frozen, so a
frozen current layer can come only from a file, and that case falls back to layer 0 on open.

The precision area (`draftbuilder-commands`, `precision`) resolves a pick: `precision::resolve::resolve`
takes the snapshot, the model space, the cursor, the aperture in drawing units (required, finite and
positive; the pixel count of the aperture setting is the host's to convert) and the settings. It applies
the running object snap set or the one-pick override, then tracking, ortho, polar and the snap step. A
one-pick `NON` suppresses object snaps only; the snap step still applies. The running set is stored in
the header encoding of `$OSMODE` (`precision::snaps`): 1 end, 2 mid, 4 center, 8 node, 16 quadrant,
32 intersection, 64 insertion, 128 perpendicular, 256 tangent, 512 nearest, 2048 apparent intersection
(read and written, no pick uses it), 4096 extension and 8192 parallel. The geometric center has no
header bit and is kept by its own drawing setting, `snap.object.geometric_center`. Bit 16384 suppresses
the running snaps and the low bits are kept; values up to 32767 round-trip.

A user coordinate system is planar, an origin and a unit X direction stored as drawing rows.
`precision::ucs::plane_transform` gives the transform that the point entry of a script needs for typed
coordinates (the script runner and the interaction controller apply it before each line). A file's
system is accepted only when it is planar and right-handed: its origin and X direction have no Z, and a
stated Y direction is the X direction turned a quarter turn counterclockwise; a mirrored or 3D system is
ignored and counted in `db.io.header_value_ignored`. The X direction is normalized directly, so a large
origin keeps it. A three-point system whose third point is on the clockwise side is refused with
`db.cmd.ucs_handedness`. The reserved systems `*current*` and `*previous*` cannot be restored or deleted.
Ortho and polar use the frame of the current system.

The history of the window shows the result of the inquiry commands, of `FIND` and of `COMPARE`
(`interaction/report.rs`). The inquiry commands report lengths and areas in the drawing length unit and precision, and angles in
decimal degrees, measured from the drawing's angle base and in its direction; coordinates are in the
current user coordinate system. Mass properties name the second moments by their integrand over the
centroidal axes: `second_moment_about_x` is `∫ y² dA`, `second_moment_about_y` is `∫ x² dA` and
`product_of_area` is `∫ x·y dA`. A list of points or objects holds at most `precision::inquiry::MAX_LIST`
(10,000) entries (`db.cmd.limit_exceeded`). A self-intersecting point sequence is measured as its boundary
runs: the area of the loops it encloses, with their orientation; it is not refused. The inquiry commands
have the command names `draftbuilder.inquiry.*`; the typed names `DIST`, `ID`, `AREA`, `LIST` and
`MASSPROP` are the only typed names of the inquiry area. Length, resolve and filter have no typed names;
`UNITS` is the typed name of the unit formats.

Not built: profiles; the display formats other than decimal; 3D point filters and coordinate systems;
the UCS icon, plan view and dynamic UCS; the drawing limits check at point entry.

Foundation gaps in this area, reported to the foundation and not compensated in the product:

- the DXF header of a file opened from DWG carries the library's angle values in radians (`$ANGBASE`,
  `$SNAPANG`): `arc-io-dwg`'s header mapping passes them unconverted; the product does not guess the
  source's units.

## Undo directives

`draftbuilder-commands::undo` reads the typed history words (`vocabulary::history_words`) and runs them
against the document's undo manager, for the script runner and the interaction controller alike. The
forms are:

- `UNDO [count]`, `U [count]` and `REDO [count]`, with a count of 1 to 1,000 written without a sign.
  A count is one transaction and so one undo step: `UNDO 3` undoes three steps in one commit, and
  `REDO 3` redoes three in one commit, which then forms one undo step of its own. A count above the
  stack fails with the foundation's `doc.undo.sequence_invalid` and changes nothing.
- `UNDO MARK name` sets a mark at the top of the undo stack; `UNDO BACK name` undoes the steps above it,
  and does nothing when the stack is already at the mark. A name is at most 128 bytes.
- `UNDO GROUP name` opens a group whose later commands form one undo step; `UNDO ENDGROUP` closes the
  innermost group. Groups nest, and the outermost one is the step.
- `OOPS` restores the objects removed by the most recent erase and reports how many came back. With
  nothing to restore it fails with `db.cmd.nothing_to_restore`.

A malformed form fails with `db.cmd.history_form`. Every form needs the `edit` permission.

Only the restore records a command name in the journal (`history.restore_erased`). Steps, marks and
groups leave no record of their own: undo and redo records are the foundation's, marks are session
state of the document, and a group is a property of the records its commands write. Marks and groups
are not stored.

The history operations are the document's own, not commands, so they stay outside the protocol: the
protocol still offers only `history.undo` and `history.redo`, one step each.

The controller counts the groups it opens (`Controller::open_groups`, also in `Outputs::open_groups`)
and refuses `UNDO ENDGROUP` for a group it did not open (`db.cmd.no_group_open`). A host closes the
controller's open groups with `Controller::close_groups(document)` before it drops the controller or
replaces the document. The application does so in the interaction's `closing` hook, when the shell
closes the tab (after any save the close makes, and before the tab leaves). The hook changes no
document content: ending a group only moves its steps onto the undo stack. The controller holds no
document, so dropping it alone cannot end a group on a document that lives on. A script ends the groups it opened when it finishes, and refuses an
`UNDO ENDGROUP` it did not open.

A waiting command is cancelled only when a history form changes the drawing. A refused form, or a
back-to-mark that stepped nothing, leaves the command at its prompt. A point, distance, or selection
prompt reads `UNDO n` as its own answer, so the history is not stepped from inside a prompt.

## Scripts and workflows

A script is a text file of typed command lines run by `draftbuilder-commands::script` through
arc-command's `CommandLine`, the same driver a user types into. Each line is one typed input:

- a line that names a command runs it, or leaves it waiting at its first prompt; a line while a prompt
  waits answers it, so the answers to a command come on the following lines;
- the empty line is Enter: it accepts the prompt's default (`PLINE` ends on Enter), or repeats the last
  command with its last parameters when no command waits (DB-CMD-011); a setting does not become the
  last command, since settings are transparent;
- a line whose first character is `;` is a comment; numbers in reports and errors count comments; a
  byte order mark at the start of the script is ignored;
- a line starting with an apostrophe runs a transparent command beside the waiting prompt (DB-CMD-012).
  Transparent are the reading commands (`get`, `list`), the inquiry commands, `current_layer` and the
  setting commands `set` and `setvar`. A setting set that way must be one whose value cannot change the
  meaning of an answer already given (`settings::TRANSPARENT_SETTINGS`: the current layer, color,
  linetype and lineweight, running snaps, ortho, polar, snap and grid). Any other setting (units, angle
  base and direction, limits, aperture, the echo and the rest) is refused with
  `db.cmd.setting_not_transparent`; the same setting is set normally when no prompt waits. Other
  commands are refused with `cmd.transparent.refused`;
- the undo directives of [Undo directives](#undo-directives): `UNDO` (or `U`) and `REDO` with an
  optional count, `UNDO MARK`, `UNDO BACK`, `UNDO GROUP`, `UNDO ENDGROUP` and `OOPS`. A group left open
  at the end of the script is closed there;
- `PICKTOLERANCE <length>` sets the distance, in drawing units, within which a point picks an object
  (default 1e-3; a positive value up to 1e6);
- before each line the session's context units follow the drawing (a bare number is read in the
  drawing's length unit) and the typed coordinates are in the drawing's current user coordinate system;
- a point typed at a prompt that asks for objects picks the topmost object (the last in draw order)
  whose curves pass through it within the tolerance. The box around the point is gathered from one
  candidate index per document revision, so the picks of a script in one revision share it. A point whose
  box does not exist at the scale of its coordinates picks nothing (`db.cmd.pick_none`). A selection also
  takes a window (`W`) or a crossing (`C`) given by two corners. A script names an object only by a point
  on it: it has no pointer and objects have no names; a typed coordinate is never snapped;
- the script stops at its first failing line and reports the line number, its text, the waiting command if
  any, and the typed error. A script that ends while a command waits fails with `db.cmd.script_pending`.
  A cancelled command is a failure too (`cmd.cancelled`); no typed line cancels at the pinned revision.

Limits, named in the error (`db.cmd.script_limit`, detail `limit`): 16 MiB of script (refused before it
runs, exit code 6), 64 KiB per line, 1,000,000 lines and 1,024 whitespace-separated tokens per line. The
script is read line by line; a script over a line limit stops at the first line that exceeds it, so the
lines before it are run. A pick or a window takes at most the 1,000,000 candidates of a space
(`db.cmd.limit_exceeded`).

Each completed command reports what it changed, from its own transaction: the objects it created, the
objects it rewrote (changed) and the objects it deleted, net within the transaction. A history step has
no transaction of its own, so its counts compare the snapshots before and after it.

The command echo setting (`command.echo`, `CMDECHO`) writes each typed line to the echo stream as a log
record before it runs; the setting is read before each line, so the line that switches it on is not
echoed. The setting is a session setting (see above).

The CLI runs a script on a package with `draftbuilder-cli script <file.draftb> --script <file>`, with
`--create`, `--save`, `--allow-edit`, `--report <file>`, `--seed <n>` (without it the run draws its seed from the operating system), `--read-root` and `--write-root`. Before anything
runs, the report path is checked against the write roots, the script file is read through a read root
(refused beyond the 16 MiB cap), a new package name is reserved, or an existing package is checked against
the read roots, and the save path is checked against the write roots when `--save` is given. A created
package whose write fails loses its placeholder. The report is the same JSON on standard output and in the
`--report` file: the lines, each completed command with its counts, the totals, the preservation reports
of the opens and saves, the skipped objects and the failure. The package is saved only when the script
succeeds and `--save` is given; a created package that is not saved is removed, and so is a created
package whose run fails. Exit codes are the shared ones.

`draftbuilder-cli script --folder <dir> --script <file>` runs the script on every `.dxf` and `.dwg` file
directly in a folder, in the order of the names, each in a document of its own. The list is made before the
first script runs, so files a script writes there are not run on. The text `{drawing}` in the script is the
name of the file without its extension: `draftbuilder.plot.file path="out/{drawing}.pdf"` gives each drawing
a PDF file of its own. A script that uses it refuses a drawing whose name has a quote, a backslash or a
control character (`db.cmd.name_invalid`). The files change only with `--save`: a drawing whose script
succeeds is then written back in place as DXF of the newest version; a DWG file cannot be saved, which fails
that drawing. `--folder` is the permission to open the drawings; what the script may do follows
`--allow-edit` and the roots, and it cannot undo the opening. A drawing that fails does not stop the others.
The report has a row for each drawing in `drawings` (`file`, the import report `opened`, the report of the
`script`, the save report `saved` and the code of the `error`) and the number of the `failed` ones; the exit
code is that of the first drawing that failed.

In the window, `SCRIPT <file>` typed with no command waiting runs a script on the open drawing. The path is
the rest of the line, with or without quotes; its folder becomes a read and write root, as for every typed
path, and a file in another folder must have been typed before the script can use it. The commands are undo
steps of their own. The history tells how many commands ran, or the line the script stopped at, with the
error of that line. `SCRIPT` is no command of the registry: the automation protocol and a script itself do
not take it. Not built: a file dialog, stopping a script with Escape (the window waits until it ends), a
pause and a repeated run.

Handles. A save writes the handles of the objects it writes; the objects that had none get handles above
a floor. The floor is the larger of the document's high-water mark and the highest handle the save has
already written for this drawing in this process. That mark is kept per drawing, keyed by its fingerprint,
in a table of 16 entries (the least recently used goes first). Its purpose: a save that is undone removes
its handles from the document, and the mark keeps those handles from being issued again for this drawing
in this process. Another drawing has another fingerprint and its handles do not depend on this one
(`tests/save_marks.rs`). A second save of an unchanged drawing keeps the handles of its entities. A new drawing's
fingerprint, and the version identifier of each save, come from the identifier stream of the run, which
is seeded by the run's seed. The `script` subcommand takes `--seed`, and so does the foundation's `run`
subcommand, which the CLI passes through; both take a decimal number without a sign, so a leading `+` is
refused. A run without `--seed` draws its seed from the operating system
(`os_seed`), so two new drawings made by two such runs differ; with the same seed the identifiers are the
same (`tests/seeds.rs`). Two limits remain: a protocol request that names no seed takes the foundation's
default of 0 (see the gap below); and a second save of the same drawing renumbers the records the export
numbers itself (tables, layouts, block markers), because the floor moved by the first save
(`save_marks.rs`, ignored test).

Foundation gaps in identifiers, reported to the foundation and not compensated in the product:

- new drawings created through the protocol without a seed share a fingerprint (the foundation's protocol
  run defaults to seed 0).

The product's workflows run as scripts, with their tests in `apps/draftbuilder-cli/tests`:

- W01 (`w01.rs`, `tests/data/w01.scr`): the team template is a DXF written
  for the test. The script creates the drawing with its layers and units, sets the running snaps, polar
  increment and grid as settings, draws the outline with a polar entry and a direct distance along a
  locked direction, draws a hole, arrays it (`ARRAYRECT`, the sources picked by point), rounds the
  corners (`FILLET`, polyline form), offsets, trims, undoes two steps and redoes one, and saves. The array
  is saved as two block references, one per item. Checks: the commands, the counts, the exact
  coordinates of the outline, its offset and the lines (to 1e-9), the hole and its array item at their
  displayed positions, the trim and the states of undo and redo, two replays with the same database before
  the save, two processes with byte-identical files (both runs with `--seed 1`: without a seed each run
  draws its own identifiers), and the handles of the file: the lines, the polylines and the two
  references, the first of which takes the array's handle; a reopen gives them back.
- W05 (`w05.rs`, `tests/data/w05.scr`, `tests/data/partner_drawing.dxf`): the partner drawing (layers, a
  closed polyline, text, a block with an insert, a custom entity and a custom object of classes the product
  does not model, extended data, an unknown header variable and a fingerprint) is opened, its preservation
  report is read, the plan is moved by a window, the layer of one wall changes, and the drawing is saved.
  Checks: the open report counts the preserved records (the custom entity, the custom object, the root
  dictionary, two classes, one application) and drops nothing; the save report has no item of the
  save's preservation reasons (none fires on this drawing); every preserved record the open reports is
  written as many times as it was read; the moved coordinates, the layers, the handles of the entities, the
  custom object written back group for group, the custom entity's groups, the wall's extended data value
  by value in order (kept as stored, not moved with the wall), the owner of each model space entity naming
  the written model space block record, the class records with their application and instance count, the
  application table, the root dictionary entry naming the custom object under its written handle, the
  identifiers of the entities after an unedited round trip, and the DWG variant (the foundation's DWG
  fixture opened and saved as DXF).

Gap tests, ignored, each with its reason (run with `--include-ignored`; each fails today):

- a custom entity does not move with the plan: it is a preserved record, not a drafting object, so the
  window cannot select it and `MOVE` cannot move it (`w05.rs`);
- a second save of an unchanged drawing writes the same bytes apart from the version identifier: the
  export gives its own records (tables, layouts, block markers) handles above the floor, and the first
  save raises the floor by the handles it bound, so the second save renumbers those records; the entities
  keep their handles (`save_marks.rs`).

Not covered by a script, with the reason:

- object snaps and polar tracking at picks: a typed point bypasses the snap resolution
  (`precision::resolve`), which reads a cursor; the resolution is tested by that module's own tests;
- `snap-from` offsets (`FROM`): no prompt accepts a base point and an offset;
- the direction of a direct distance by pointer: only the `<angle` lock is scriptable;
- moving a custom entity or object: a preserved record is not an object of the drawing;
- cancelling a command: no typed line cancels one at the pinned revision, so the cancel error is not
  reachable from a script;
- saving a DWG file in place (M3) and a save to an older version (DB-DBASE-029).


### Lisp routines

A script file named `.lsp` is a Lisp routine ([DB-AUTO-015](../product/capabilities/18-customization-automation.md)
to DB-AUTO-021). `script` runs it with the same flags, on a package or on every drawing of a folder:

- the interpreter (`crates/draftbuilder-lisp`) runs in a process of its own. It writes one request in a line
  and reads one answer in a line, in the message form of the automation protocol; the table of the requests
  is in `draftbuilder_lisp::host`. The application answers them in `draftbuilder_commands::routine`;
- `command`, `command-s` and `vl-cmdf` give their arguments to the engine that runs scripts, so a point picks
  an object, a window selects and the units follow the drawing as they do there. What a routine gives to a
  selection prompt is gathered until Enter (`""`), as a user selects; a selection set gives all its objects. A
  command that refuses an answer is an error of the routine. An Enter with no command waiting does nothing;
- `entget` gives an object as a list of the group codes of a DXF file, from the same mapping as the export
  (`arc_draft_dxf::object`). Points are one list and angles are in radians. `entmod` changes the object to such a
  list; a code that the list does not have stays as it is, so the list may hold only the changes. `entmake` and
  `entmakex` make an object, or a layer, from a list; an older polyline and a block reference with attributes come
  in several lists and end with `SEQEND`. `entdel` erases, and does not bring back. `entlast`, `entnext` and
  `handent` find objects: `entnext` goes on in the order in which they are drawn, from a block reference to its
  attributes, and after the model space to the layouts. The changes are commands, so locked layers and the undo
  step are respected. A type that the drafting model does not have is refused, never dropped silently;
- extended data (`-3`) is read for the applications that `entget` names and replaced one application at a time;
- `ssget` selects with the methods `X`, `A`, `L`, `P`, `I`, `W`, `C`, `WP`, `CP`, `F` and a point, in the order in
  which the objects are drawn, and without a method it asks the user. The filter takes wildcards, the relational
  tests and the groups `<AND`, `<OR`, `<XOR` and `<NOT` of the code -4, and a missing color, linetype or the like
  counts as its standard value. `sslength`, `ssname`, `ssadd`, `ssdel` and `ssmemb` work with the set;
- `tblsearch` and `tblnext` read the layers, linetypes, text styles, dimension styles and blocks: names, flags, and
  the main values of layers, text styles and blocks. `(assoc -2 ...)` of a block is its first object;
- `getvar` and `setvar` read and set the settings by either name. A setting that DraftBuilder does not have is
  named once in the output; the routine gets back what it set, and the drawing does not change;
- the changes of a routine are one undo step. `UNDO` with `BEGIN` or `END` therefore does nothing in a routine,
  and its other forms are refused. When the routine fails, or its process ends early, all its changes are
  taken back and the package is not saved (`db.cmd.routine_failed`, `db.cmd.routine_stopped`). `exit` and
  `quit` end a routine without a failure;
- the `*error*` function is called with the text of the error while the local variables still have their
  values. `vl-catch-all-apply` catches every error but the end of the memory;
- `load` reads a file through the read roots; the process of the routine opens no file itself;
- `open`, `close`, `read-line`, `read-char`, `write-line`, `write-char` and `princ`, `prin1` and `print` with a file
  read and write text files in the granted folders; `findfile` gives the whole path of a file there. A name
  without a folder is in the folder of the routine while it loads, and in that of the drawing afterwards. What
  a routine writes replaces the file in one step at `close`, or when the routine ends, also when it fails. Files are not part of
  the undo step. New files are UTF-8, with a byte order mark when the third argument of `open` is `utf8-bom`; a
  file in the older code page stays in it. A routine cannot write a `.lsp` file (`db.cmd.routine_file`), so that
  one cannot spread itself;
- `(getvar "DWGNAME")` and `(getvar "DWGPREFIX")` are the name and the folder of the drawing's file, and empty
  for a drawing never saved or in a run without the window;
- limits: 10,000 nested calls, 512 MiB of values, 16 MiB per string, 64 MiB per request and 10,000,000 answers.
  A routine that never ends runs until the program is stopped;
- a file that is not UTF-8 is read in the Turkish code page, which differs from the Western European one in six
  letters.

In the window ([DB-AUTO-017](../product/capabilities/18-customization-automation.md) to DB-AUTO-019):

- `APPLOAD` loads a file, and `SCRIPT` does too when the file is named `.lsp`. A function named `c:name` is then a
  command that is typed by its name; a name or an alias of DraftBuilder comes first. Enter repeats it. A line
  in parentheses is evaluated and its value shown, and `!name` shows a variable;
- the setting `routines.start` names Lisp files, with semicolons between them, that every drawing loads when it
  opens. Only the user sets it; a file beside a drawing is never loaded by itself;
- `getfiled` opens the file window, or takes a typed path, and grants the folder of the file. Escape gives `nil`.
  The folder of the drawing's file is granted to its routines;
- one process runs the routines of a drawing and keeps what they defined until the drawing is closed. The
  window answers its requests for a few milliseconds in each frame (`Controller::advance`), so it stays
  usable, and it takes no other command until the routine ends;
- `getpoint`, `getcorner`, `getdist`, `getangle`, `getorient`, `getint`, `getreal`, `getstring`, `getkword` and
  `entsel` ask with the prompt of the window: object snaps, the rubber line from the base point and typed
  coordinates work. `ssget` gathers what the user selects until Enter. Points are in drawing units in the current user coordinate system. `initget` limits the
  next answer (nothing, zero, negative, any text) and names its keywords; its other bits have no effect;
- `pause` in a `command` call gives the command to the user for one answer. A command that the routine leaves at
  a prompt is the user's afterwards, as an undo step of its own;
- Escape at a question ends the routine with the error `Function cancelled`, and what it did stays as one undo
  step. Escape while the routine works stops it and takes its changes back; the functions stay defined. When
  the routine catches that too, a second Escape ends the process and what it had defined is gone.

In a run without a user a question is an error of the routine (`db.cmd.routine_no_user`).

Not built yet: block definitions made with `entmake`, changes of table records, `trans`, `nentsel` and `ssnamex`,
the picking modes of `ssget` (`_:S`, `_:L`), dictionaries, deleting, renaming and listing files, fractional length formats
in `rtos` and degrees with minutes in `angtos`, a Lisp expression as the answer of a prompt, and
the commands of routines in the suggestions and as buttons.

## Interaction

`draftbuilder-commands::interaction` is the headless controller of the windowed application. It owns
the `CommandLine` of one document, the cursor, the selection, the pending window and the dynamic
input, and turns each event into the next `Outputs`: the prompt with its options, the history, the
rubber band or window, the snap marker, the tracking paths, the dynamic input fields, the selection,
the resolved cursor and the errors as codes with message identifiers and details. Points are in
meters, the convention of the prompts; the controller converts to drawing units for the resolution and
the selection methods.

- Typed lines go to the command line; an empty line accepts the prompt's default, or, with no command,
  starts the last command again at its first prompt (an interactive restart, not the repeat of the
  script runner, which runs the last parameters again).
- A pointer move resolves the cursor through `precision::resolve` with the object snap found in a
  `SnapIndex` kept for one revision and space: the index is built again only when the revision changes.
  Hovering an object snap point acquires it, and tracking paths run through the acquired points when no
  object snap decides. Ortho, polar and the snap step apply as the precision rows say. The pointer
  direction is set from the last point, so a typed distance is a direct distance.
- A click answers the active point prompt with the resolved point, or an object prompt with the object
  under the pointer. With no command, a click on an object adds it to the selection; a click on empty
  space starts a window, and the second click finishes it as a window (drawn left to right) or a
  crossing (right to left), added to the selection. A selection prompt takes the same window.
- A selection prompt takes the keywords of `vocabulary::SELECTION_OPTIONS`, typed or as `Event::Option`
  (the prompt lists them as options, and the prompt's own keywords win): `all`, `last` and `previous`
  are gestures; `window` and `crossing` take the next two corners whatever their order; `wpolygon`,
  `cpolygon` and `fence` take vertices (clicks) until an empty line closes them (`interaction::gather`,
  refused below the vertex limit of the selection methods or with too few vertices, which keeps the
  prompt waiting). Single mode, the default, answers the prompt with the objects of one gesture.
  `multiple`, `add` and `remove` switch to multiple mode: gestures collect objects (add or remove), the
  collected set is shown as the selection, `undo` takes back the last gesture (the last 32 are kept),
  `single` drops the collection, Escape drops the collection and any shape while the prompt keeps
  waiting, and an empty line answers the prompt with the collection (refused when it is empty). The
  gathered set is bounded by the selection limit (10,000, `db.cmd.limit_exceeded`).
- Shift-click (`Event::ShiftClick`) removes the object under the pointer from the selection, or, at a
  selection prompt, from the collection of multiple mode.
- `Event::History` carries one undo directive, and a typed undo word read with no command waiting does
  the same (see [Undo directives](#undo-directives)); `undo_steps` lists the stacks for a host to show.
- A lasso (`Event::Lasso`, the free-hand outline from the press to the release, in meters) selects by
  window polygon when the drag ends at or right of its start, else by crossing polygon, with the same
  gestures as a prompt polygon. Vertices within the linear tolerance (`tolerance::drafting`) of the one
  before are dropped, and so is a closing vertex, before the polygon is built; a self-crossing outline is
  refused by the polygon rule (`db.cmd.selection_invalid`, reason `polygon`), it is not split or repaired.
  A lasso while a window or a polygon of a keyword is pending is refused (`db.cmd.selection_invalid`,
  reason `gesture_pending`) and the pending corners or vertices stay.
- Noun-verb (DB-SEL-009): the first selection prompt of a command takes the session's current selection
  when that prompt takes entities (a selection with entity types, as trim's and extend's edges do; an
  id list without types is never filled this way). Only the objects the selection can use are offered:
  visible objects on thawed layers, locked ones kept so that the command refuses them with its own
  error. The pre-selection is consumed when the command runs or asks its next prompt, and it becomes
  the previous selection, which `previous` brings back after a later cancel. A cancelled or failed
  command keeps the selection. A set the prompt refuses is reported once and the prompt waits with the
  selection kept. Typed `previous`, `selection` and the keyword `undo` (with nothing gathered, which
  steps back the prompt answer) follow the same rules at a prompt; a gesture that changes nothing
  records no selection change, so `previous` keeps its set.
- Escape clears a locked field or a pending window first, then cancels the command, and with no command
  clears the selection. Undo steps back one prompt answer of a command, else the document history.
- A transparent line (`'` prefix) runs beside the waiting command through the command line's rules.
- Locked dynamic fields (distance and angle from the last point, or X and Y) compose the point on Enter
  or a click. A field's text is read by the foundation's `prompt::parse_length` and `prompt::parse_angle`,
  as the command line reads one value (units, feet and inches, expressions, the byte cap), in the session's
  units of the drawing; text the reader refuses is `db.cmd.value_invalid` and keeps the prompt (DB-SNAP-024).
- A typed `undo` at a prompt that reads no text steps back the prompt answer, as the undo event does, also
  at a pick or point prompt (the foundation would refuse the word with `cmd.prompt.unreadable`); the
  controller's test `a_typed_undo_steps_back_trim_from_its_target_prompt_to_the_edges_answer` covers it.
- Point modifiers (DB-SNAP-010) are one-shot: while a point prompt waits, the keyword `FROM`, `TEMPTRACK`
  or `MIDBETWEEN` (typed, or as `Event::Option`) starts one. A keyword that the prompt's own options
  claim (by identifier or one-letter shortcut, not by label) is the command's, and no modifier starts
  (`interaction::acquire::claimed_by`). `FROM` takes a base point, snapped like any pick, and then the
  point of its offset step: the dynamic fields or a click are measured from the base, and typed
  unprefixed coordinates are relative to it. `TEMPTRACK` takes an origin, and the next point is
  aligned with that origin only. `MIDBETWEEN` takes two points and answers the prompt with their
  midpoint. While a modifier waits, typed text is read as its point by the foundation's point reader
  (the prompt's forms, the current user coordinate system and the defaults). An empty line is refused
  with `db.cmd.point_pending`. Escape, undo, another option that answers the prompt, and the end of the
  command drop the modifier at once, with its temporary origin, cursor and pointer direction. While a
  modifier waits, the command's last point does not measure its points, except the offset of `FROM`.
  Only the last point of a modifier answers the prompt (`precision::points`, `interaction::acquire`).
  Output: `Outputs::modifier`.
- Typed points read in the current user coordinate system: before each command-line step the controller
  sets the plane transform of `precision::ucs`, as the script runner does.
- `UNITS` (`draftbuilder.precision.units`, DB-SNAP-030) sets the length and angle formats, their
  precision, the angle base and the clockwise flag as drawing settings: one undoable step, validated
  by each setting's own range, and no stored coordinate changes (`precision::units`).
- Cylindrical (`distance<angle,z`) and spherical (`distance<angle<elevation`) typed points (DB-SNAP-020):
  the foundation reads both forms, with relative and world prefixes, but every point prompt of the product
  is planar (`PointDims::Two`, planar `Point2` entities), so the product refuses them with `cmd.prompt.range`
  (detail `reason` = `dimensions`) and changes nothing (`apps/draftbuilder-cli/tests/script_engine.rs`). A height or an elevation
  needs a point prompt that accepts three dimensions and a model that stores Z, which is a change of the
  DXF mapping and needs a human decision. The planar polar and relative forms, in millimeters and under a
  rotated user coordinate system, are exact in `apps/draftbuilder-cli/tests/script_engine.rs`.
- Not built in the precision area, as foundation or window gaps: the dynamic fields also ignore the current user
  coordinate system and the drawing's angle base, while typed points honour both: a known gap of
  DB-SNAP-021 (the fields are measured in world coordinates from the base); the isometric and polar snap styles and the
  isometric planes (DB-SNAP-017, 018); the 3D point filters (DB-SNAP-011); the snap marker cycling
  with Tab and the tracking entry mode (DB-SNAP-009, 023); the grid display (DB-SNAP-016).

The host supplies the object pick through `ObjectPicker`; the headless `CrossingPicker` picks the
topmost object whose curves cross the pick box.

**In the window.** `apps/draftbuilder/src/interaction.rs` adapts the controller to the shell's
`Interaction` trait of `arc-app`: the product registers a factory, and each tab owns one controller.
The adapter only translates.

- Units. The controller works in meters; the drawing and the viewport work in drawing units, which the
  arc-gpu draft extractor draws as stored (the space unit sets only linetype and plot scale). The
  adapter multiplies points and apertures by `meters_per_unit` going in and divides overlay points
  going out. A new drawing is metric, so its unit is the millimeter.
- Permissions. Before each event the adapter hands the host session's permissions to the controller
  (`set_permissions`). The controller's commands and history steps need `Edit` in that set. The
  pinned foundation gives the shell's session `Edit` on every tab, so on a read-only tab this holds
  only after the foundation stops giving `Edit` there.
- Pointer. A primary click becomes `Click` and a hover `Move`, with a pick aperture of five pixels
  converted to drawing units and then to meters. A non-finite or non-positive pixel scale is treated as
  absent, and the event is not consumed.
- Command line. Submitted lines become `Submit`; a repeat (Enter on an empty line with no command)
  becomes an empty `Submit`; Escape and cancel become `Escape`; undo and redo become `Undo` and `Redo`.
  The clear-selection intent becomes `Escape`, which clears a pending window or locked fields as well.
  Any other intent is returned to the caller and run with the shell's `cx.invoke`.
- Dynamic input. Edits become `Field`, Tab becomes `Tab`, Enter becomes an empty `Submit`. An unlocked
  field shows no text, so typed characters append to an empty field; a locked field shows the text typed.
- Output. The prompt, options, history, the rubber line or window, the snap marker for the kinds the UI
  kit draws, the dynamic input fields and the selection. A pending window or locked fields count as a
  selection to clear. History lines are localized: a command that ran, a cancelled one, undo and redo.
- Document changes outside the controller. At each event the adapter compares the document revision with
  the one it last saw; a change made elsewhere (a menu command, a file operation) cancels the active
  command and drops the window and the locks.
- Errors. A hover error is not kept. A click or dynamic error is kept until the next line action that has
  no error of its own and is reported there once. A line action reports its own error first, then a
  failed invocation, then the kept error. Error codes, categories, arguments and details are carried over.

Known gaps of this glue:

- The commands the controller runs (a typed or picked `LINE`, for instance) commit to the tab's document
  directly, not through `Application::invoke`. Their read-only protection is the permission handover
  above, not the application's check, so the handover depends on the foundation change.
- The shell calls `output()` without an event, but the adapter detects an outside change only at the next
  event, so a change made elsewhere shows at the next pointer or line action.
- Tracking paths are not drawn, and the option bar has no parameter controls.
- The history labels of the command and cancel lines use the command identifier as their argument.
  Turkish catalogs (`locales/tr-TR`) exist for the commands, io and application crates; only the commands
  catalog has a test, which checks its identifiers and placeholders against en-US.

**Command line lookups.** The controller answers these questions from its registry, its session and its
history. None changes the drawing.

- Input recall. `RecallPrevious` and `RecallNext` (Up and Down) put the input line before or after the
  one recalled last into `Outputs::recalled`; past the newest line the text is empty. A submitted line
  starts the recall again. `ClearHistory` drops the history lines. `Controller::search_history` returns the
  input lines that contain a text, newest first.
- History length. The session setting `command.history.length` (10 to 1000, default 200) sets how many
  history lines are kept.
- Suggestions. `Controller::suggest` ranks the typed names, aliases and setting names: recently run
  commands first, then names that start with the text, then names that contain it. An empty text suggests
  the recent commands. When nothing matches, the command whose typed name is closest, within a third of the
  text's length, is suggested as a correction. `command.autocomplete.on` and `command.autocorrect.on`
  (both on by default) turn these off.
- Palette and help. `Controller::search_commands` ranks commands by identifier, typed name, alias and the
  words of the label key. Results carry message identifiers and aliases, not text. `Controller::help` gives
  a command's entry in any name form, or the active command with its prompt (message identifier and option
  labels) when no name is given. The host localizes the messages.

Not built in this area: the palette shows no keyboard shortcut (no shortcut table exists yet); scripts and
the Lisp interpreter define no commands, so the palette finds only the product's commands; the calculator
and expressions at prompts need `arc-solve`, which the product does not depend on yet; alias and profile files are
stored text formats that are not specified; copy and clipboard of history lines and the Up and Down keys
belong to the window. The lookups are tested in `tests/command_lookup.rs`.

### Window

- Command tabs. `apps/draftbuilder/src/tabs.rs` arranges the commands in the tabs Home, Insert, Annotate,
  Layout and output, and Tools. A button types the command's name, so a button and the command line take one path.
  The icons are original drawings (`apps/draftbuilder/icons/README.md`).
- Assistant. The panel lets a program that speaks the Model Context Protocol work on the open drawing
  through `draftbuilder-cli mcp --attach`; each change is approved in the window
  ([connect an assistant](../engineering/connect-an-assistant.md)).
- Properties. `draftbuilder-ui` shows the fields of the selected objects. Layer, color, linetype and
  lineweight change through `draftbuilder.property.change`, the other fields through
  `core.draft.entity.modify`; lengths, areas and other measures are read-only. Fields that hold a nested
  value with several forms, such as the content of a multileader, are not shown.
- Grips. A selected object shows its grips in the viewport. A click on a grip starts
  `draftbuilder.modify.grip` (`GRIP`) for it, the object is previewed at the pointer, and the next point
  moves the grip. Move, rotate, scale and mirror from a grip, and several hot grips, are not built.
- PAN moves the view of the window by the displacement between two points and is no undo step.
- Files. `NEW`, `OPEN`, `SAVE`, `QSAVE`, `SAVEAS`, `CLOSE`, `QUIT` and `EXIT`, typed with no command waiting,
  run the file commands of the shell; `OPEN` and `SAVEAS` take a file after the name. A prompt for a file (`PLOT`,
  `HATCHLOAD`, `INSERTFILE`, `COMPARE`, `DWGOUT`, `WBLOCK`, `XATTACH`, `XREF`, `IMAGEATTACH`, `PUBLISH`, `SHEETSET`, `NEWSHEETSET`, `APPLOAD`) opens the file window when Enter is pressed, and takes a name without a folder as a file in the
  folder of the drawing.

The headless tests (`tests/interaction.rs`) drive the controller with event sequences on a metric drawing
and check the outputs and the drawing. The adapter's unit tests (`apps/draftbuilder/src/interaction.rs`)
drive its pointer, line and dynamic methods on a document without a display. `apps/draftbuilder/tests/tabs.rs`
draws a frame of the shell without a window.

## Testing strategy

- **Round-trip corpus.** DWG and DXF files from the suite corpus repositories, each with owner,
  license and checksum, are opened and saved; object counts, handles, preserved content and geometry
  are compared, and an independent reader checks every written file
  ([dwg-compatibility.md](dwg-compatibility.md)).
- **Fuzzing.** The DWG and DXF readers, the Lisp reader, the alias, linetype, pattern, plot style
  and shape-font parsers are fuzzed continuously; every crash fix adds a regression input.
- **Command scripts.** Behavior is specified as script tests: a starting drawing, a sequence of
  command-line tokens, and expected database state, so interactive and non-interactive paths are
  tested by the same files.
- **Plot comparison.** Plotted sheets are rasterized and compared with reference images at fixed
  resolution, on all three platforms.
- **Lisp conformance.** A suite of routines covers each supported function with expected results.
- **Performance budgets.** The targets above run as benchmarks in CI and fail the build when exceeded
  by the configured margin.
- **Accessibility and localization.** Tests check accessible names, keyboard reachability and that
  every user-visible string comes from a message catalog.
