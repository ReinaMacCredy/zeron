The [Git](zeron://docs/git) page lists a project's GitHub pull requests and opens each one in a native view, with an AI chat that knows the PR. It reads GitHub through the GitHub CLI, so install `gh` on the device and run `gh auth login` once.

## The list

Click **Git** in the rail and pick a project. **Pull requests**, under **Changes**, lists the open ones of its GitHub repository.

- Choose **Mine**, **To review** or **All open**. Each shows its count.
- The search button matches a title, number, status or author.
- **+** opens GitHub to start one from the branch you are on.

Each row shows the review and the checks. Click one to open it beside the list. **Graph** or Escape goes back to the branches, **Show in graph** goes to its commit, and **Check out** switches to its branch.

## A pull request

The PR view has three sections. Switch with the pill at the bottom, or press 1, 2, or 3 when no field has focus. Press Escape to close the PR.

| Section | What it shows |
| --- | --- |
| **Summary** | Status, review, branch, changes, checks, the description, and the **Merge pull request** card |
| **Code** | The changed files and their diffs |
| **Activity** | Comments and review threads, with a comment box and **Review**: **Approve**, **Request changes**, or **Comment as review** |

The title bar has **Refresh pull request**, **Copy link**, and **Open in default browser**. The **Hand off to an agent** card on Summary opens a new session with a prompt ready for **Review**, **Address feedback**, **Fix failing checks**, or **Resolve conflicts**.

## Ask AI about a pull request

Click the chat button next to the section pill (tooltip **Ask AI**), or press `/`, to open the PR chat dock; click it again to fold the chat. The button shows a spinning ring while the agent works and a badge with the number of new replies. A dot on it means you left an unsent message in the folded chat.

Ask about the change or hand off work. Above the message box, chips show the context a new chat gets: the PR (`#123 owner/repo`), its **Diff**, its comments, and its **Checks**. Hover a chip and click its × (**Remove context**) to leave that part out. The context goes with the message that starts the chat.

The dock header has **New chat**, **Open as thread** to move the chat into a normal session, and **Fold chat**. With **Chat history** set to **Keep per PR** and **New chat when idle** set to a time, it also shows how long the chat has left before Zeron starts a fresh one.

Cmd+R (**Toggle right sidebar**) opens and closes the right pane on the Git page too.

## Native view or browser

In [Settings > General](zeron://settings/general), under **Links**, **Open pull requests in** chooses **Pull request view** or **Default browser**. It applies to PR badges and the list. Pull requests outside github.com always open in the browser, and PR links inside a chat follow your normal link setting.
