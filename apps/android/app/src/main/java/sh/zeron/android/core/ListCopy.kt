package sh.zeron.android.core

import uniffi.zeron_core.FrontGroup
import uniffi.zeron_core.FrontPage
import uniffi.zeron_core.PullRequestGroups
import uniffi.zeron_core.SectionView
import uniffi.zeron_core.SessionRow
import uniffi.zeron_core.WorkspaceChange
import uniffi.zeron_core.WorkspaceSnapshot

/**
 * The app's own copy of the core's list. Only what moved comes over, and goes on top of the copy it was read for.
 * What lists the threads of `front` and `archived` a second time stays empty here: a project's `sessions`,
 * `projectless` and `pullRequests`.
 */
internal class ListCopy {
    var snapshot: WorkspaceSnapshot? = null
        private set
    private val rows = HashMap<String, SessionRow>()
    val revision: ULong get() = snapshot?.revision ?: 0uL

    /** False where the copy has moved on from what the change was read for. */
    fun take(change: WorkspaceChange): Boolean {
        val startsOver = change.since == 0uL
        if (if (startsOver) change.revision < revision else change.since != revision) return false
        if (startsOver) rows.clear() else change.gone.forEach(rows::remove)
        val fresh = change.rows.associateBy { it.id }
        rows.putAll(fresh)
        val old = snapshot.takeUnless { startsOver }
        fun threads(ids: List<String>) = ids.mapNotNull(rows::get)
        fun kept(list: List<SessionRow>) = if (list.any { it.id in fresh }) list.map { fresh[it.id] ?: it } else list
        val front = old?.front
        snapshot = WorkspaceSnapshot(
            revision = change.revision,
            computedAtMs = change.computedAtMs,
            pinsReady = change.pinsReady,
            synced = change.synced,
            front = FrontPage(
                pinned = change.pinned?.let(::threads) ?: kept(front?.pinned.orEmpty()),
                sections = change.sections?.map { SectionView(it.id, it.name, it.collapsed, threads(it.sessions)) }
                    ?: front?.sections.orEmpty().map { it.copy(sessions = kept(it.sessions)) },
                recent = change.recent?.let(::threads) ?: kept(front?.recent.orEmpty()),
                groups = change.groups?.map { FrontGroup(it.id, it.name, threads(it.sessions)) }
                    ?: front?.groups.orEmpty().map { it.copy(sessions = kept(it.sessions)) },
                settled = change.settled?.let(::threads) ?: kept(front?.settled.orEmpty()),
                nested = change.nested?.mapValues { threads(it.value) }
                    ?: front?.nested.orEmpty().mapValues { kept(it.value) },
            ),
            projects = change.projects ?: old?.projects.orEmpty(),
            projectless = emptyList(),
            pullRequests = PullRequestGroups(emptyList(), emptyList(), emptyList()),
            archived = change.archived?.let(::threads) ?: kept(old?.archived.orEmpty()),
            devices = change.devices ?: old?.devices.orEmpty(),
        )
        return true
    }
}
