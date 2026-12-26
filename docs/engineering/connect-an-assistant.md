# Connect an assistant

How a program that speaks the Model Context Protocol reads and changes the drawing that is open in the
window. How the connection works is specified in `arc-core`
([commands and automation](https://github.com/ACKaraca/arc-core/blob/main/docs/architecture/commands-and-automation.md)).

## Connect

1. Open a drawing and select the **Assistant** tab beside the properties. Click **Allow an Assistant**.
   The panel says that access is allowed and that nothing is connected yet.
2. Click **Copy Connection Settings** and paste them into the list of Model Context Protocol servers of
   the assistant. They look like this, with the path of the command-line program that is in the folder
   of the application:

   ```json
   {
     "mcpServers": {
       "draftbuilder": {
         "command": "C:\\DraftBuilder\\draftbuilder-cli.exe",
         "args": ["mcp", "--attach"]
       }
     }
   }
   ```

3. Restart the assistant and ask something about the drawing, such as "which layers does it have?". The
   panel then says that it is connected.

The setting stays: the next time it is enough to start the application. The assistant works on the
drawing of the active tab.

## Approve changes

Each change is shown in a card first: the command, its values and how many objects it creates, changes
and deletes. Nothing is applied before the answer, and the drawing can be used while the card waits.

- **Apply** makes this change.
- **Decline** refuses it; the assistant is told.
- **Apply This and the Next 50** lets a longer job run without a question for each step. **Ask Again** ends
  that, and so does the end of the connection.

Each applied change is one undo step.

## What an assistant may do

It may read the open drawing, get a picture of its model space and run the commands that change the
drawing. It cannot open, save or export files, and it cannot change settings. **Remove Access** ends the
connection at once.

The application sends nothing over the network. What the assistant does with the drawing data it reads is
up to that program and its settings.

## When it does not connect

| What you see | What to do |
|---|---|
| The assistant reports `cmd.socket.io` with the reason `not_running` | Start DraftBuilder and check that the Assistant tab shows access |
| The reason `clients` | The settings file grants access to several programs; remove the others in the Assistant tab |
| `cmd.document.unknown` | No drawing is open |
| The panel says that the command-line program is missing | Keep `draftbuilder-cli` in the folder of the application |

Without the window, `draftbuilder-cli mcp <file.draftb> --allow-edit --save` serves a package on its own;
its changes are not shown for approval.
