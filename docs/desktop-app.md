# Desktop app

The app shows the same vault as the CLI and your agents, and updates as they write. It runs on macOS
([install](../README.md#install)). Back to the [README](../README.md).

The pictures show a demo vault, in the development build in a browser. To get the same one from a checkout, see
[Development](development.md#desktop-app).

![Today: overdue and due tasks, with agent work folded below](screenshots/today-light.png)

## Views

| View | Shows |
|---|---|
| **Inbox** | Tasks without a project |
| **Today** | Overdue and due today. **Mine** or **Everyone** |
| **Upcoming** | The days ahead |
| **Waiting on me** | Questions from agents, failures, and tasks blocked by one of yours |
| **Projects** | A project's tasks by section |
| **Agents** | Who is working on what, and each agent's memories and scratchpads |
| **Notes**, **Memories** | Read, edit and search both |

Task views switch between list, table and board. Filters and grouping can be saved as your own views.

![A project as a board, with sections as columns](screenshots/project-shards-launch-board-light.png)

## Add a task

Press `q` and type it the way you would say it.

![Quick add, with each part of the sentence recognised](screenshots/quick-add-light.png)

| Write | Sets |
|---|---|
| `#project` | Project |
| `/section` | Section |
| `@label` | Label |
| `p1` to `p4` | Priority: urgent, high, normal, low |
| `+name` | Assignee, a person or an agent |
| `tomorrow 5pm` | Due date |
| `every weekday` | Repeat. `every!` counts from the day you finish |
| `{friday}` | Deadline |

## Work with agents

Open **Chat** with Cmd/Ctrl+J to talk to a linked text-only ACP adapter. **Ask about task**
includes a removable task excerpt in your draft. Select **Send** to start a turn and
**Stop** to end the session. [Chat setup and trust requirements](workspaces.md#chat-in-the-desktop-app)

Assigning a task to an agent puts it in that agent's queue. To have an agent claim tasks and
write back to the queue, start an external session or set up a scheduled agent.
[Scheduled agent setup](agent-tasks.md)

When an agent asks something, it appears in **Waiting on me**. Type the answer and send: it is added to the
task and the `needs-input` tag is removed.

![Waiting on me, with an answer field under each question](screenshots/waiting-light.png)

## Keyboard

| Key | Does |
|---|---|
| `q` | Add a task |
| `⌘K` | Command menu |
| `/` | Search |
| `j` / `k` | Next and previous task |
| `e` | Complete |
| `s`, `v`, `l`, `a` | Schedule, move, label, assign |
| `⌘Z` | Undo |
| `?` | All shortcuts for the current view |

## Settings

The vault folder, your identity, members, appearance, Todoist and shortcuts. Who you are comes from
`[core].me`, and names and colours of people and agents from
[`[[members]]`](configuration.md#people-and-agents-in-the-desktop-app).
