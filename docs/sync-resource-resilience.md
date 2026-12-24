# Bounded chat synchronization

Historical chat count must not determine concurrent network resource use. Local
inspection, a document's lifetime, and its sync client's lifetime are separate.
The changes require no manual data cleanup. They do not change the OS file limit.

## Admission and lifetime

`DocHost::open_local` returns the one authoritative writable document and installs
its durable publication subscription. `open` additionally requests synchronization;
it does not spawn a connection immediately. Boot salvage first inspects snapshots
and rollback sources without registering handles. Legacy epochs are treated as
recovery sources, not evidence the adopted chat2 transcript is healthy. A real
candidate waits for catch-up and rechecks under the command/import locks. Failed
recoveries retry from durable metadata.

Before reserving a slot, the dispatcher selects an operation using snapshot
epoch metadata and current registry ownership. Cold snapshots are loaded only
after a slot is available, then eligibility is checked again against the opened
document. A saturated host can scan durable jobs without deserializing their
histories. Modern chats
join normally; only the owning host seeds a legacy chat. Wakes for an explicitly
foreign legacy chat retire by captured version without touching outgoing batches
or consuming a slot. A missing registry row still represents a possible new chat,
and a local chat2 epoch still overrides stale legacy registry metadata. A modern
registry row overtaking an old handle defers admission until cutover replaces it,
without retiring its wake.

A single dispatcher per host admits at most 96 clients, up to four per 100 ms tick, or
28 where the process may open fewer than 4096 files or the limit is unknown. The number
is set once, when the engine starts, from the limit it got after asking for 10240 as the
desktop app does; Windows has no such limit and gets 96. A process that hosts no engine,
a phone app included, keeps the small number. Everything below holds at either.
The disk backlog is paged by chat ID, rather than
materialized as thousands of documents or semaphore-waiting tasks. A served quiet
background client releases its slot; a warm interactive client has a 10 s reuse
grace after catch-up completes. Incomplete catch-up cannot be retired by that
idle grace. Closing clients retain their slots until teardown completes, while
the dispatcher continues admitting other work and handling durable jobs. The
bounded set of close tasks is tracked and joined before the host's final
snapshot; actor ownership is retained throughout shutdown so a cancelled close
cannot detach the actor.
All session waits, including handshake, backfill and backpressured sends, are
interruptible by shutdown. Pending batches on an existing
client do not count as contention. A slot whose client is closing is already
promised to the first chat in line, so nobody else gives way for it.
Transcript/queue views
and agent writer leases protect resident documents, but transport ownership is
now scheduled separately.

## Who has a slot

`doc_host/slots.rs` holds the rules and nothing else, so its tests run them at any
number of chats and slots. What a chat asks for decides:

- **Followed**: a chat hosted here that another device shows. It is never taken
  out while it is shown. All but four slots can go to these; past that, the ones
  opened longest ago count as running.
- **Live**: its turn runs or waits for an answer, or it is a leased sub-agent
  transcript, or another device hosts it and it is open here.
- **Errand**: it has a batch to send, a wake to answer or a checkpoint to post, and
  is done once that is over.
- **Spare**: an idle chat hosted here with nothing known to do. It is fetched once,
  when a slot is free, and closes after its grace. The lease of an idle agent
  process or a window on this computer keeps the document and nothing else.
  Reading such a chat, a thread summary included, asks for no socket at all.

The line is in that order, with a new visit to a chat another device hosts after
the followed ones, a turn that just started before errands, and running chats that
lost their slot after them. An errand gives its slot back as soon as it is over;
while running chats fill all slots, four slots at most serve errands, so many short
texts go out side by side and cost running chats seconds, not half a minute. One
that takes longer than 30 seconds, such as a long catch-up, stops counting among
those four and is not cut for up to five minutes.

While there is a slot for every chat that needs one, no running one loses its own,
except for the moment an errand borrows it. With more, the running ones that nobody
follows take turns: every one keeps its slot for about 30 seconds and the one that
had it longest goes, one at a time and at least five seconds apart when only one
waits. At 37 running chats in 28 slots each is without a socket for about 10 seconds
in 40, close to the 24 % that is the least possible. A turn that starts does not wait
for that rotation.

A device that shows a chat keeps a token-rate watch open for it over the device
link, which does not need the chat's own socket; desktop and phone apps have sent it
since version 0.2.132. An older app is only noticed by what it sends into the room,
for 15 seconds each time. The window of this computer sends the same watch locally
and does not count: it reads the document. A phone that disappears without closing
its link holds the slot until the edge drops the link.

## Focus and service turns

`FocusChat {chatId}` records explicit viewport navigation, including returning to
an already open thread or live subagent panel. It uses a monotonic sequence,
separate from the cache's access timestamp. Automatic opens, MCP reads, agent
output, watch retries and socket reconnects do not refresh this priority. Frozen
subagent transcripts still use static blobs and do not request a socket on focus.

With spare slots, a new document connects without displacing another. At local
capacity, a new focus first reclaims the connection of a chat that needs none,
then a view-only connection, then an active writer's connection. The last two
yield only when more chats need a slot than there are. Within those classes,
the least recently focused document yields first. A displaced focus cannot
immediately win its slot back merely by reconnecting. User navigation can request
it again explicitly.
Stopping sync never stops the agent or removes its writer lease, local document,
durable outbox or publication subscription. Offline edits upload on its next turn.

A chat that got its slot by waiting resists focus preemption for 30 seconds, so
repeated navigation cannot continually cancel it. The latest focused resident stays
connected while other connections rotate. A connection that has not caught up
yields after five minutes. Work found only in the store is loaded when a slot is
on its way to it, not before. A full set of running turns therefore delays
background work instead of starving it indefinitely.
These deadlines bound scheduling opportunities on a healthy transport, not
completion time under an unavailable server or arbitrarily large backlog.

The process socket budget separately reports `socketWaiting`. If another profile
is waiting at the global cap, a host can yield an aged connection even below its
own local cap. Socket admission remains FIFO across profiles; focus ordering is
per profile. The same teardown accounting and service safeguards apply. No
rotation runs solely because an already-connected document has pending updates.

A live subagent's independent transcript consumes one of the same slots as a
parent chat. Thus 20 parent chats plus 28 live subagent transcripts request 48
clients, more than a profile with 28 slots has. Twenty agents is a measured workload
recommendation, not an agent-launch limit or a reservation of 20 sync slots.

Desktop transcript, queue and subagent watches, MCP reads and remote watch
proxies own explicit RPC cancellation handles. Closing a quiet view or finishing
a one-shot MCP read releases its lease without waiting for another document
event. `subscribe_scoped` owns cancellation without waiting for the first item;
`subscribe_checked` additionally waits for server acknowledgement.

Process-wide chat data budgets allow four socket lifetimes more than one host has
slots, 100 or 32, four simultaneous dials and eight HTTP requests. At most six
background HTTP requests hold slots, leaving two for interactive requests. Socket
permits live in the pump until teardown; HTTP permits cover the response body. Dial starts are spaced by 50 ms. HTTP idle
pool retention is bounded separately. Registry/device control links are outside
the chat budget; Git, terminal processes, DNS, Happy Eyeballs connection attempts
and other features still consume descriptors outside it. These caps leave room
for them but cannot guarantee headroom against arbitrary unrelated resource use.

A typed EMFILE/ENFILE cause pauses chat admission for two seconds. Reconnects use
jitter and the same budgets, including the HTTP fallback. Admission has at most
128 queued permit requests. Cancelling client construction aborts its actor and
fallback; it cannot detach a socket-owning task.

Caller-owned handles protect the open-to-subscribe handoff without the former
30 s document eviction exemption. Watches, explicit agent writer leases, active
bounded clients, pending host commands and failed publication writes protect
resident state. Legacy document Arc ownership remains a conservative guard.
Periodic cache eviction runs even when no document changes. Its limits, 12
documents and 80 MiB, count only documents it may evict: those in use take no
room from the ones kept warm. Network teardown does
not detach the durable local-update subscription. Failed outbox writes retain a
memory copy, pause new client admissions, and retry; already-running agents and
persistence continue. Memory containing unpersisted edits is never intentionally
reclaimed to satisfy the cache target.

## Durable progress and wake protocol

SQLite migrations add a durable work table, a monotonic version clock, and a
reconciliation cursor. A wake receipt is retired only after catch-up, command
acceptance and successful snapshot persistence, closing the crash-before-debounce
window. The dispatcher discovers unacknowledged/rejected outbox
batches after restart without a UI open. Checkpoint obligations use the existing
idempotent publication path. Snapshot and cursor persistence remain atomic.

A renewed wake on an existing client requests a fresh row read on that transport
instead of closing the socket. Monotonic catch-up tickets fence each receipt:
neither an older in-flight backfill nor an older HTTP pull can acknowledge a newer
wake. Wake reads and gap repairs are serialized on the socket; HTTP fallback can
also satisfy a ticket with a complete subsequent pull. Request serialization is
separate from replay classification: fresh wake rows remain live. A complete
HTTP pull clears an existing row gap only if no newer gap was observed during
that pull. Receipt retirement still
requires command acceptance and snapshot persistence. Failed reads retain the
durable job and use the existing transport recovery deadlines.

New hosts advertise `nudgeAck=1`. The edge persists a wake before sending it and
keeps it until the host confirms local durable admission. An opaque token fences
old ACKs against newer wakes for the same chat. Delivery uses a 64-receipt window
and a five-second alarm for retry. A reconnect starts a fresh window.

The edge keeps at most 4096 distinct queued chat wakes. At capacity it returns 503
without discarding accepted work, and persists an overflow reconciliation marker.
The host accepts that marker durably, waits for registry synchronization, and
scans owned chat IDs in resumable pages of 32. The sender's command/outbox remains
the source of truth; a wake is only a notification to look for work.

Deploying the edge before or after the engine is supported: old edges omit tokens,
and old hosts receive legacy delivery without ACK requirements (in pages rather
than a full replay burst). Legacy hosts retain their former best-effort guarantee;
they cannot acknowledge or process the new reconciliation marker. No deployment
is performed by this change. Database changes are additive; downgrading loses
the new delivery/resource guarantees.

## Diagnostics and validation

`SyncStatus.resources` exposes process budget use/limits, pending admissions, open
documents, cumulative document loads, retention reasons, durable batch/job counts, Linux descriptor count
and the Unix soft descriptor limit. A per-chat `state` and additive
`ChatConnectivity.syncState` distinguish local, queued, connecting, synchronized,
offline and storage-error states. The selected chat's connection caption displays
queued sync or persistence trouble without exposing internal limits.

Relevant checks:

```
cargo test --locked -p zeron-engine --test sync_resources -- --nocapture
cargo test --locked -p zeron-engine --lib --test session_publication --test restart_resume --test misc --test born_chat2_race --test message_queue --test transcript_salvage
cargo test --locked -p zeron-sync --lib
cargo test --locked -p zeron-rpc --test device_room
cargo check --locked -p zeron-ui
cd edge
npm run typecheck
npm test
```

The resource regression lowers RLIMIT_NOFILE to 256 only in an isolated child,
queues 1000 chats, serves real loopback WebSockets, drops connections together,
checks bounded documents/transports, repeatedly launches Git, waits for durable
work to drain, and checks socket release on shutdown. It measures a two-worker
headless test process, not the complete desktop application's platform baseline.
The workerd tests use real DO SQLite and sockets for old ACKs, retry, overflow and
more-than-256-wake delivery. Other coverage checks restart publication, lost ACKs,
checkpoint rejection, constructor/shutdown cancellation and the view-attachment
race. Loopback lifecycle tests hold 28 valid checkpoints beyond the idle
grace, verify durable snapshots after release, and admit an unrelated chat while
a renewed wake waits on a peer stalled before ROWS_DONE without replacing it.
The 48-chat regression runs three waves of wake receipts and local edits with
eight viewed/writer clients, checking zero reconnects for those clients,
the 28-client cap, and complete durable backlog drainage. The tests in
`doc_host/slots.rs` replay minutes of load on a simulated clock: the share of time
running chats spend without a slot at every count, followed chats among 34 running
ones, bursts of short texts, and a 40-second catch-up. Additional tests cover
spare capacity, active outboxes at capacity, retiring only one client for one
waiter, and stale socket/HTTP replies arriving after a newer wake.
Another 48-chat case fills all 28 slots with fresh views and drains the waiting
jobs after one view closes. Lifecycle tests serialize their process-wide budget
use while the normal test runner stays parallel. Regressions cover metadata-only
cold discovery before a service turn, focus handoffs without immediate reconnect
ping-pong, accidental reads that do not count as focus, and writes made while an
active writer's sync is queued. Three delivery waves across 48 parent/subagent
writer documents assert remote receipt of every marker and both connection caps.
A real-time test lets cold work pass after the 30-second deadline without ending
any of the 28 resident writers. Forty writers across two profiles exercise global
contention below each profile's local cap. Scoped MCP reads and remote watch
cancellation still release quiet views; wake/HTTP tests retain replay and gap
fencing coverage.

Admission regressions also queue twelve foreign legacy wakes (including missing
room-generation metadata), assert prompt interactive admission and receipt
retirement, then repeat the wake burst. Controls cover a wake preceding its
registry row, modern non-host readers, a local epoch overriding stale registry
metadata, host reassignment while waiting, version-fenced retirement, and
preservation of pending outbox bytes.
