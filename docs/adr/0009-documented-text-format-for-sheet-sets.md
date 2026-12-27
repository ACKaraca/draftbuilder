# ADR-0009: Sheet sets are a documented text format of the suite

DraftBuilder stores sheet sets in its own `.arcsheets` files, whose format is published in this
repository.

- **Status:** accepted
- **Suite context:** [suite decision records](https://github.com/ACKaraca/arc-suite/tree/main/docs/adr)

## Context

A project has many drawings, and its sheets need one list with numbers, titles and an order. Existing
sheet set files use a format without a public specification, so reading them would need the analysis of
files, which the clean-room rule excludes. The list belongs to several drawings, so it cannot live in one
of them.

## Decision

- A sheet set is a JSON text file with the extension `.arcsheets`, as described in
  [sheet set format](../architecture/sheet-set-format.md).
- The file refers to drawings by relative paths and holds nothing of their content.
- Fields that a reader does not know are kept.
- Existing sheet set files are not read. A set is built from the drawings and layouts that they refer to.

## Consequences

- A sheet set can be read, compared and merged with ordinary text tools and by other programs.
- A set of another program has to be built again: `NEWSHEETSET` takes a folder of drawings, but
  numbers and titles are entered by hand.
- Two people who change one set at the same time overwrite each other: the last write wins.

## Alternatives considered

- **A document package.** Gives history and locking, but needs a program of the suite to read a short list.
- **A list inside each drawing.** The copies would differ as soon as one drawing is changed alone.

## Reopen when

A public specification of an existing sheet set format appears, or sets are shared through Arc Hub and need
merging.
