package dev.phonebridge.app.devices

/** The kinds of request a PC can make that have an Ask / Always / Never answer. */
enum class ConsentKind(val key: String, val label: String) {
    Control("control", "control of this phone"),
    Screen("screen", "a screen share"),
    Camera("camera", "a camera request"),
    Audio("audio", "an audio share"),
}

/**
 * Whether a consent window that is being destroyed owes the PC a "declined" (ruling R10.1: Back denies, and so does any
 * close without an answer). [settled]: the PC already has its answer, or the share that will give it has taken over;
 * a "yes" to Relay's own question does not settle it while Android's prompt is still up. Not for a recreation (rotation, theme), which asks the same
 * question again.
 */
fun declineOnClose(settled: Boolean, haveRequest: Boolean, changingConfig: Boolean): Boolean =
    !settled && haveRequest && !changingConfig

/** Whether a "blocked by Never" note may be shown again: at most one per PC and kind a minute. */
fun shouldNotifyBlock(lastMs: Long?, nowMs: Long): Boolean = lastMs == null || nowMs < lastMs || nowMs - lastMs >= 60_000L

/** The note shown when a request was refused without a prompt because the PC is set to Never. */
fun blockedText(kind: ConsentKind, pc: String): String = "Blocked ${kind.label} from $pc (set to Never)"

/** What a request from one PC does: go ahead without asking, ask the person, or refuse without asking. */
enum class ConsentStep { AutoAllow, Ask, AutoDeny }

/**
 * The step for a request given what the person chose for that PC. Never refuses without a prompt; Always allows
 * without a prompt, except while the phone is locked, where it still asks (a request must not be answered for the
 * person while they are not there); Ask asks.
 */
fun consentStep(perm: Allow, keyguardLocked: Boolean): ConsentStep = when (perm) {
    Allow.Never -> ConsentStep.AutoDeny
    Allow.Always -> if (keyguardLocked) ConsentStep.Ask else ConsentStep.AutoAllow
    Allow.Ask -> ConsentStep.Ask
}

/**
 * Whether the person's own tap (an `armed` request) answers Relay's question, as "Allow once" would. Never stays
 * refused and a locked phone still asks; the unlock gate and Android's own prompts are not Relay's question.
 */
fun tapAnswers(perm: Allow, keyguardLocked: Boolean, armed: Boolean): Boolean =
    armed && !keyguardLocked && perm != Allow.Never

/** The three answers every Relay question offers (ruling P5). "Allow once" answers only this request and is never stored. */
const val ANSWER_DENY = "Deny"
const val ANSWER_ALLOW_ONCE = "Allow once"
const val ANSWER_ALWAYS = "Always allow"

/** The answers a question shows: "Always allow" only when the PC's id is known, so the answer can be stored for it. */
fun consentAnswers(alwaysOffered: Boolean): List<String> =
    listOf(ANSWER_DENY, ANSWER_ALLOW_ONCE) + if (alwaysOffered) listOf(ANSWER_ALWAYS) else emptyList()

/**
 * Whether "Always allow" is written now: only once the person said yes to every prompt in the way, Relay's and
 * Android's own capture prompt. A cancelled Android prompt stores nothing.
 */
fun alwaysStoredNow(chosenAlways: Boolean, androidPromptOk: Boolean): Boolean = chosenAlways && androidPromptOk

/** What a question window does with a request that arrives while it is open (fix round 1, I2). */
enum class SecondAsk {
    /** Nothing is open (or the open one was answered): show the new request. */
    Show,

    /** The request shown already (its notification tapped again): keep it as it is, timer included. */
    Same,

    /** Another request: it is refused as busy and never replaces the one the person is reading. */
    Busy,
}

/** [openId]: the request the window shows and has not answered, or null. */
fun secondAsk(openId: Long?, incomingId: Long): SecondAsk = when (openId) {
    null -> SecondAsk.Show
    incomingId -> SecondAsk.Same
    else -> SecondAsk.Busy
}

/** Peer ids that have a switch turned on (clipboard sync, notifications or auto-accept), for the node's per-peer filter. */
fun peersWith(all: Map<String, Any?>, peerIds: List<String>, key: String): List<String> =
    peerIds.filter { all["$it/$key"] == true }
