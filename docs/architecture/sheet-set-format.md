# Sheet set format

The `.arcsheets` file lists the sheets of a project. Each sheet is a layout of a drawing. This document
is the specification of version 1 ([ADR-0009](../adr/0009-documented-text-format-for-sheet-sets.md)).

## File

A UTF-8 text file with one JSON object. A reader accepts a leading byte order mark; a writer writes none,
indents by two spaces and ends the file with a line feed.

```json
{
  "format": "arc-sheet-set",
  "version": 1,
  "name": "School extension",
  "properties": { "Project number": "2417" },
  "sheets": [
    {
      "id": 1,
      "number": "A-101",
      "title": "Ground floor",
      "subset": "Plans",
      "drawing": "plans/ground.dxf",
      "layout": "Sheet 1",
      "properties": { "Issue": "2" }
    }
  ]
}
```

| Field | Type | Meaning |
|---|---|---|
| `format` | text, required | `arc-sheet-set` |
| `version` | integer, required | The version of the format. A reader refuses a version it does not know |
| `name` | text | The name of the set |
| `properties` | object of texts | Properties of the project by their names |
| `sheets` | list | The sheets in their order, at most 1000 |

| Field of a sheet | Type | Meaning |
|---|---|---|
| `id` | integer from 0 to 4294967295, required | Names the sheet in commands. No two sheets have the same one, and it never changes |
| `number`, `title` | text | The number and the title |
| `subset` | text | The subset of the sheet, with `/` between the names of nested subsets; empty for none |
| `drawing` | text, required | The DXF or DWG file, relative to the folder of the sheet set with `/` as the separator. A whole path only where no relative one exists, such as another drive |
| `layout` | text or null | The layout; null for the model space |
| `properties` | object of texts | Properties of the sheet by their names |

## Rules

- A field that is not named here is kept as it is when the file is written again. A change that an older
  reader would misread gets a new version number.
- The file holds no content of the drawings: a sheet that is renamed in the set stays as it is in its
  drawing.
- A program reads and writes the drawings only in the folders it was given. A sheet whose drawing is
  elsewhere stays in the set and is reported as missing.
