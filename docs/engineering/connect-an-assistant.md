# Connect an assistant

How to talk about the open drawing with a model on your own computer or of a provider on the internet, and how a program that speaks
the Model Context Protocol reads and changes the drawing that is open in the window. How the connection works is specified in `arc-core`
([commands and automation](https://github.com/ACKaraca/arc-core/blob/main/docs/architecture/commands-and-automation.md)).

## Talk to a model on this computer

1. Start a program that serves a model with the chat completions interface on this computer. The model
   has to support tool calls.
2. Open a drawing and select the **Assistant** tab beside the properties. Enter the address, such as
   `http://localhost:8080/v1`, and the name of the model. Click **Save**.
   Small models often do not find the right command; one with about 7 billion parameters did when this
   was tried.
3. Write what you want to know or change and press Enter. Shift+Enter starts a new line.

The message and what the assistant reads from the drawing go to that address and nowhere else. The assistant stays with the drawing the message was written
about, also when you choose another tab. **Stop** ends the answer; changes you applied stay and can be
undone. **New conversation** forgets what was said.

## Talk to a model of a provider

1. Enter the `https://` address of the chat completions interface of the provider, such as
   `https://models.example.com/v1`, the name of the model, and the API key of your own account there.
   Click **Save**. The provider charges your account for what is sent.
2. **Test** sends one short message without anything of the drawing and shows what the provider answered.
3. Before the first message about a drawing, the panel says what is sent and to which address.
   **Allow for This Document** holds for this drawing until it is closed.

The key is kept in the credential store of the operating system and in no file of the application.
E-mail addresses, telephone numbers and the folders of file paths are taken out of what the assistant reads
from the drawing. Everything else that it reads, such as texts, names and coordinates, is sent. Addresses of
other computers without `https://` are refused.

## Connect another program

1. Open a drawing, select the **Assistant** tab and its page **Other programs**. Click **Allow an Assistant**.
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

The application sends nothing to other computers, except to the provider that you entered. What the assistant does with the drawing data it reads is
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
