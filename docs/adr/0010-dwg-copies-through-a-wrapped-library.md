# ADR-0010: DWG files go through a wrapped library and are written only as checked copies

DraftBuilder reads and writes DWG with the library `acadrust` behind `arc-io-dwg`, and writes a DWG file
only as a new copy that is read again and compared.

- **Status:** accepted
- **Suite context:** [suite decision records](https://github.com/ACKaraca/arc-suite/tree/main/docs/adr)

## Context

[ADR-0004](0004-pure-rust-dwg-from-public-specification.md) allows an existing library after a review of
its provenance ([OQ-02](../product/open-questions.md)). The review found that `acadrust` is pure Rust under
MPL-2.0, which is on the allowlist, but that its DWG code was not written from the public specification
alone: parts of it are ported from another permissively licensed library and were checked against files of
other programs. Drawings have to be handed over as DWG before a writer of the project's own could exist.

## Decision

- `acadrust` is an exception to the clean-origin condition of ADR-0004, made by the maintainer for this
  library only. It is used unmodified. Code of the project is not written from its source.
- The library stays behind `arc-io-dwg`, whose interface is bytes and the neutral model, and the writing
  behind one module of `draftbuilder-commands`. Another implementation can take its place without a change
  elsewhere.
- `DWGOUT` always writes a new file. A path that exists is refused, `SAVE` keeps refusing `.dwg`, and the
  open drawing keeps its own file.
- Before the file reaches the disk it is read again and compared with the drawing, entity by entity. What is
  missing or changed is listed to the user and in the loss report.

## Consequences

- Drawings can be handed over as DWG of versions 2000 to 2018 now.
- Editing a DWG file in place waits: a drawing from a DWG file is saved as DXF or as another DWG copy.
- The comparison uses the reader of the same library, so an error that the reader and the writer share is
  not found. The check with an independent reader stays a part of the validation plan
  ([dwg-compatibility.md](../architecture/dwg-compatibility.md)).
- A distribution that contains the library offers its source as MPL-2.0 asks; code that only uses it may
  have any license.

## Alternatives considered

- **A writer of our own from the public specification.** The aim of ADR-0004, and the largest single piece
  of work in the product; it can still replace the library.
- **A membership-licensed SDK.** Its terms do not fit the redistribution of the product.
- **DXF only.** Many recipients accept DWG only.

## Reopen when

The origin of the library is questioned, it is no longer maintained, or files it wrote fail in other
programs.
