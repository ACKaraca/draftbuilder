# Manual test guide

A tour of the application for a person with a mouse and a keyboard, with the result to expect at each
step. What exists is listed in the [architecture overview](../architecture/overview.md#implemented-in-m0).

## Start

- **A packed build (Windows).** Unpack the zip and start `draftbuilder.exe`. The applications are not
  signed, so Windows warns at the first start.
- **From source.** `cargo run --release -p draftbuilder`. The pinned toolchain is installed by `rustup`
  on the first build. A DXF file named on the command line is opened.

Settings, recent files and logs are in `%APPDATA%\draftbuilder` on Windows,
`~/Library/Application Support/draftbuilder` on macOS and `~/.local/share/draftbuilder` on Linux.

## How the command line works

A command starts from its button or from its name on the command line; both ask the same questions.
Enter ends each answer, Enter on an empty line takes the value between `<` and `>` or ends the command,
and Escape cancels it. With no command waiting, Enter starts the last command again. Points are typed
as `100,50`, relative points as `@100,50` and polar points as `@100<45`, or clicked. The words in
`[ ]` are options; type their letter or press the button above the drawing.

In the steps below, `RECTANG`, `0,0`, `5000,4000` means: type each part and press Enter after it, and
"Enter" means Enter on an empty line. A new drawing is in millimeters.

## Tour

The middle mouse button moves the view and the wheel zooms. Press Escape twice before each step, so that
nothing is selected and no command waits: a command that asks for objects takes the selected ones.

| # | Do | Expect |
|---|---|---|
| 1 | `DIMSTYLE`, `Standard`, `50`, then Enter three times | Dimensions are now sized for a sheet at 1:50 |
| 2 | `RECTANG`, `0,0`, `5000,4000` | A rectangle |
| 3 | `OFFSET`, `200`, click the rectangle, click inside it, Enter | A second rectangle 200 inside the first |
| 4 | `LINE`, `6000,0`, `9000,0`, `9000,3000`, Enter | Two lines |
| 5 | `FILLET`, click the one line, click the other, `500` | The corner is round |
| 6 | `CIRCLE`, `6500,2500`, `400` | A circle |
| 7 | Click the circle, click the small square on its right side, click somewhere else | The circle follows the pointer and keeps the new radius |
| 8 | With the circle selected, choose another color and type a radius in the Properties panel | The circle changes at once |
| 9 | `LAYER`, `Walls`, then choose `Walls` in the layer list of the Home tab, and draw a line | The Properties panel shows the layer `Walls` for the new line |
| 10 | `HATCH`, `s`, `50`, click inside the rectangle, Enter | Diagonal lines fill the area around the click |
| 11 | `TEXT`, `500,3000`, `250`, `0`, `Living room`, Enter | The text at that place |
| 12 | `DIMLINEAR`, `0,0`, `5000,0`, `2500,-600` | A dimension that reads 5000 |
| 13 | `BLOCK`, `TABLE`, `6500,2500`, click the circle, Enter; then `INSERT`, `TABLE`, `7500,2500` | A second circle; both are references of one block |
| 14 | `ATTDEF`, click one of the two circles of step 13, `NO`, `Table number`, `1`, click above the circle, `250`; then `ATTEDIT`, click the other circle, `2` | Both circles get a number at the same place; the second then reads 2 |
| 15 | Click a circle, Ctrl+C, then with the pointer over the drawing Ctrl+V and click a place; open a new drawing and press Ctrl+V there, click a place, then `ZOOM`, `e` | A second circle in the drawing, and the same block with its attribute in the new drawing |
| 16 | Undo with Ctrl+Z until nothing changes, then redo with Ctrl+Y | Every step goes back and returns exactly |
| 17 | `LAYOUT`, `n`, `Plan`, `a3`, `l` | A tab `Plan` appears under the drawing |
| 18 | Press the tab `Plan`, then `MVIEW`, Enter, `50` | The drawing at 1:50 in the middle of an A3 sheet |
| 19 | `PREVIEW`, then choose `Model space` as the page and another scale; then `PLOT`, Enter, Enter, Enter, and choose a place for `plan.pdf` | The page as it will be plotted, first of the sheet, then of the model space; then a PDF of one A3 page; 5000 mm measure 100 mm on it |
| 20 | `SAVEAS` and choose `plan.dxf`; close the application and open the file again | The drawing, the block, the dimension and the layout are as they were |
| 21 | Open a DXF file of your own | It is drawn; save it under a new name and compare the two in another application |
| 22 | Open a new drawing, `XATTACH`, Enter, choose `plan.dxf`, click a place; then change and save `plan.dxf` in its own tab, and here `XREF`, `reload`, Enter | The other drawing is shown as one object, and after the reload with the change |
| 23 | `IMAGEATTACH`, Enter, choose a photo, click a place; then `IMAGECLIP`, click its edge, click two corners, Enter; save the drawing, close it and open it again | The photo is shown under the lines, then only the part between the corners, also after opening again |
| 24 | `TABLE`, `3`, `2`, click a place; then `TABLEDIT`, click the edge of the table, click the title cell, `Doors`, click a cell of the first data row, `2`, click the one below it, `3`, Enter | A table with a title across its three columns and the two numbers |
| 25 | `MLEADER`, click the photo, click beside it, `Photo of the site`, Enter; then `MLEADEREDIT`, click the new line, `a`, click another place | An arrow from the text to the photo, then a second one from the same text |
| 26 | Move and erase something in `plan.dxf` without saving, then `COMPARE`, Enter, choose `plan.dxf`; then press Escape | What is new or changed is colored, what only the saved file has is red, and the command line lists the differences; Escape takes the colors away |
| 27 | Save the first four lines below as `bolt.lsp`; `APPLOAD`, Enter, choose it; then `BOLT`, click two places, `8`; then Enter, Escape | The command line names the new command `BOLT`; it asks with a rubber line, and draws a line with a circle at each end; Enter asks again and Escape ends it. `U` takes the whole bolt back |
| 28 | Add the last five lines below to the file and load it again; then `BIGGER`, select a few circles and lines with a window, Enter | Only the circles become red and twice as large, and one `U` takes it back |
| 29 | Save the block after it as `points.lsp`, write its whole path in the setting `routines.start` (**View > Settings**), open a new drawing, draw two circles, then `POINTS`, `all`, Enter, and choose a name | The new drawing names the command `POINTS` by itself; the file window opens, and the CSV file has a line with X and Y for each circle |
| 30 | Put a few drawings with layouts in one folder, open one of them, then `PUBLISH`, Enter, Enter, and choose a name | One PDF file with a page and a bookmark for each layout that holds something, in the order of the file names; the command line tells the number of pages |
| 31 | `NEWSHEETSET`, Enter for the folder of the drawing, Enter, and choose a name | The **Sheet set** panel lists a sheet for each layout. A click shows the fields of a sheet: change its number, title and subset; move it with the buttons; type `A-101` under the list and press **Number Sheets** |
| 32 | **Publish…** in the panel, and choose a name; then **Draw Sheet List** and click a point | The PDF file follows the order of the panel, with number and title as bookmarks; the drawing gets a table with them |
| 33 | In the **Assistant** panel, enter the `https://` address of a provider, a model and your API key, then **Test** | A wrong key is refused with a message. With a valid one, the panel asks for this drawing before the first message is sent |
| 34 | `DWGOUT`, Enter, choose a new name, Enter for version 2018 | The command line lists what the copy lacks or says that every object is in it. Open the file in another CAD program and compare it with the drawing: dimensions, hatches, texts and layouts |

```lisp
(defun c:bolt (/ a b r)
  (setq a (getpoint "First hole: ") b (getpoint a "Second hole: ") r (getreal "Radius: "))
  (command "LINE" a b "") (command "CIRCLE" a r) (command "CIRCLE" b r)
  (princ))
(defun c:bigger (/ s i d)
  (setq s (ssget '((0 . "CIRCLE"))) i 0)
  (repeat (if s (sslength s) 0) (setq d (entget (ssname s i)) i (1+ i))
    (entmod (append (subst (cons 40 (* 2 (cdr (assoc 40 d)))) (assoc 40 d) d) '((62 . 1)))))
  (princ))
```

```lisp
(defun c:points (/ s i d f n)
  (setq s (ssget '((0 . "CIRCLE"))) i 0)
  (if (and s (setq n (getfiled "Circle centers" "" "csv" 1)) (setq f (open n "w")))
    (progn
      (repeat (sslength s)
        (setq d (cdr (assoc 10 (entget (ssname s i)))) i (1+ i))
        (write-line (strcat (rtos (car d) 2 2) ";" (rtos (cadr d) 2 2)) f))
      (close f)))
  (princ))
```

More to try: `TRIM`, `EXTEND`, `MIRROR`, `ROTATE`, `ARRAY`, `POLYGON`, `ELLIPSE`, `SPLINE`, `MTEXT`, `REVCLOUD`, `BOUNDARY`,
`DIMALIGNED`, `DIMRADIUS`, `DIMARC`, `DIMORDINATE`, `TABLEMODIFY`, `FIND`, `LIST`, `DIST`, `AREA`, and `SCRIPT` with a text file that holds such lines.

## An assistant on the drawing

Follow [connect an assistant](connect-an-assistant.md), then ask for "a circle with radius 500 at 0,0".
The card names the command and one new object, the drawing stays usable, **Apply** draws the circle and
`U` takes it back.

## Without the window

Folders and files are given as absolute paths:

```sh
draftbuilder-cli script /work/a.draftb --script /work/a.scr --create --save --allow-edit --read-root /work --write-root /work
draftbuilder-cli run /work/a.draftb --write-root /work --command PLOT --params '{"path":"/work/a.pdf"}'
```

The first line of the script of a new drawing is `NEW`. A script file named `.lsp` is a Lisp routine: save
`(command "NEW") (repeat 5 (command "CIRCLE" (list (setq x (+ 10 (if x x 0))) 0) 3))` as `/work/a.lsp` and
name it in place of `a.scr`; the drawing has five circles in a row.
 `draftbuilder-cli commands` lists every command with its parameters.

## Known limits

- The window opens DXF and DWG and saves DXF: saving a drawing from a DWG file asks for a new DXF file, and
  the DWG file stays as it was; `DWGOUT` writes a DWG copy. A line above the drawing names the kinds of objects of the file that are missing.
  DWG files of programs other than ours have not been tried yet; reports are welcome.
- A DXF drawing has no recovery after a crash; the yellow line above the drawing says so. Save often: the three
  versions before the last save stay beside the drawing as `<name>.backup-<n>.dxf` (setting `backup.count`, 0 turns them off).
- There are no dynamic blocks or constraints.
- A plot goes to PDF, SVG, PNG or TIFF, not to a printer.
- A dimension style holds the values that the prompts of `DIMSTYLE` ask for and no more after a DXF round trip.
- Sizes of text, dimensions and hatches follow the drawing, not the sheet: without step 1 and the scale in
  step 10, they are too small to see in a drawing of a building.

## Reporting

Search the [issues](https://github.com/ACKaraca/draftbuilder/issues) first. A report holds the steps, what
you saw, what you expected, the version (`draftbuilder --version`) and, when it is not confidential, the file.
