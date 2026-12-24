The Git page shows a project's changes, its pull requests and the graph of its branches, and lets you stage, commit, pull, push, merge and more. It needs no chat.

## Open the Git page

Click **Git** in the rail. Two menus at the top choose what you look at:

- The project.
- The checkout: **Main checkout**, or a worktree one of your chats works in.

The branch menu at the top right switches branches or creates one. **…** beside it has **Fetch**, **Pull** and **Discard all changes**.

From a chat, click **Git page** in its **Changes** or **History** tab to open the page on that chat's checkout.

![The Git page](git-page.jpg)

## Commit

**Changes** lists the files of the checkout.

- Tick a file to stage it, or use **Stage all**. Click a file to see its diff in place of the graph; Escape brings the graph back.
- Hover a file and click the arrow to discard its changes. It asks first.
- Type a message and click **Commit**, or press Cmd+Enter. The menu beside it has the other ways to commit.
- **Write with AI** drafts the message from the staged files. It is there when a chat works in the checkout.
- The button beside **Commit** is the next step with the remote: **Publish branch**, **Push** or **Pull**, with the number of commits.

## The graph

Every branch is drawn in its own color, newest commit first. The filled chip is the branch you are on, an outlined one is a remote's, and a tag has a tag icon. A dot on a branch means a chat works there; hover it for the chat's name. An arrow after a subject marks a commit you have not pushed. A number beside a branch is its pull request.

- **Every branch** picks the branches to show, and hides the remote ones.
- The search button finds commits by message, or one by its id.
- Click a commit to unfold it in place, with its full message, its parents and its files. Click a file for its diff.

Right-click a commit, or click a branch's chip, for what can be done to it:

| Action | What it does |
| --- | --- |
| **New branch from here**, **Add tag** | Asks for a name |
| **Check out this commit**, **Switch to** | Moves the checkout there |
| **Cherry-pick**, **Revert** | Adds one commit to the branch you are on |
| **Merge into**, **Rebase onto this** | Asks first |
| **Reset to here**, **Delete branch** | Asks first, and says how many commits go |
| **Compare with** | Shows the files that differ |

When a merge, rebase, cherry-pick or revert conflicts, Zeron undoes it and lists the files. **Start a chat** opens a chat with the conflict in its message. **Pull** rebases your commits; if your uncommitted changes conflict with what came in, the conflict stays in the files for you to resolve.

## Pull requests

Under **Changes**, **Pull requests** lists the open ones of the project's GitHub repository: **Mine**, **To review** and **All open**. Click one to review and merge it beside the list. **Show in graph** goes to its commit and **Check out** switches to its branch. See [Pull requests](zeron://docs/pull-requests).

The section shows only for a project with a GitHub remote, while the GitHub plugin is on.

## Merge queue

When a chat runs the project's [merge queue](zeron://docs/threads), a **Merge queue** card sits above **Changes**. Its first row is the batch being tested now, or the last one merged, and **Next batch** lists the branches handed in since. Click a row to see it beside the list. It follows the queue as it goes, and after a restart too.

- **Branches**: each one in the batch, with what you asked its chat for. Click one for **Open chat** and **See changes**. A branch sent back says why.
- **Checks**: each check with how long it took, or how long it has been running, and its log when you click it. A check that failed says whether it also fails on the main branch.
- Commits the chat that runs the queue added to the batch itself, such as a fixed conflict, are listed by name.
- **Approve checks**, **Approve and merge** and **Let it through** answer the same card the chat showed you, in that chat: either place shows the answer. An approval covers the commit the card was about, never a later one.
- **Send back…** returns a branch to its chat with your note. The batch goes on without it.
- **Undo merge** puts the main branch back where the last batch found it, while nothing has landed on it since and it was not pushed. Files you have not committed stay as they are. Its branches wait in the queue again, and each lands again only once you say yes to it.
- The gear shows the checks you allowed.

The card shows for a project on this device. Only you can answer it: an agent, another device or a plugin cannot.
