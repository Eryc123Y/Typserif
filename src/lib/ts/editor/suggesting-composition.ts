import { Annotation, ChangeSet, Prec, StateEffect, StateField, Transaction, type ChangeSpec, type EditorState, type Extension, type Text, type TransactionSpec } from '@codemirror/state';
import { EditorView } from '@codemirror/view';
import { deleteDirection, editBetween, isRemoteSync, keepCaret, notSentToCollaborators, type DeleteDirection, type SuggestingHandlers } from './suggesting-edits';

interface PendingComposition {
    base: Text;
    local: ChangeSet;
}

const COMMIT_DELAY_MS = 30;
const IME_KEY_CODE = 229;

const setPendingComposition = StateEffect.define<PendingComposition | null>();
const commitRequest = Annotation.define<boolean>();

const pendingComposition = StateField.define<PendingComposition | null>({
    create: () => null,
    update(value, transaction) {
        for (const effect of transaction.effects) {
            if (effect.is(setPendingComposition)) return effect.value;
        }
        return value;
    }
});

function localOnly(state: EditorState) {
    return [...notSentToCollaborators(state), Transaction.addToHistory.of(false)];
}

function keepComposing(transaction: Transaction, pending: PendingComposition | null): TransactionSpec {
    const base = pending?.base ?? transaction.startState.doc;
    const local = pending ? pending.local.compose(transaction.changes) : transaction.changes;
    return {
        changes: transaction.changes,
        selection: transaction.selection,
        scrollIntoView: transaction.scrollIntoView,
        effects: [...transaction.effects, setPendingComposition.of({ base, local })],
        annotations: [...localOnly(transaction.startState), Transaction.userEvent.of('input.type.compose'), keepCaret.of(true)]
    };
}

function rebaseRemote(transaction: Transaction, pending: PendingComposition): TransactionSpec {
    const specs: ChangeSpec[] = [];
    transaction.changes.iterChanges((fromA, toA, _fromB, _toB, inserted) => {
        specs.push({ from: fromA, to: toA, insert: inserted });
    });
    const remote = ChangeSet.of(specs, pending.base.length);
    return {
        changes: remote.map(pending.local, true),
        effects: setPendingComposition.of({ base: remote.apply(pending.base), local: pending.local.map(remote) }),
        annotations: localOnly(transaction.startState)
    };
}

function commit(handlers: SuggestingHandlers, state: EditorState, pending: PendingComposition, extra: ChangeSet | null, direction: DeleteDirection): TransactionSpec {
    const typed = extra ? pending.local.compose(extra) : pending.local;
    const revert = pending.local.invert(pending.base);
    const reverted = state.update({ changes: revert, filter: false }).state;
    const edit = editBetween(pending.base, typed, direction);
    const cursor = edit && edit.original !== edit.replacement ? handlers.onEdit(edit, reverted) : null;
    const fallback = revert.mapPos(state.selection.main.head, 1);
    const position = Math.max(0, Math.min(cursor ?? fallback, pending.base.length));
    return {
        changes: revert,
        selection: { anchor: position },
        scrollIntoView: true,
        effects: setPendingComposition.of(null),
        annotations: [...localOnly(state), keepCaret.of(true)]
    };
}

export function filterComposition(transaction: Transaction, handlers: SuggestingHandlers): TransactionSpec | null {
    const pending = transaction.startState.field(pendingComposition, false) ?? null;
    if (isRemoteSync(transaction)) {
        return pending && transaction.docChanged ? rebaseRemote(transaction, pending) : null;
    }
    if (transaction.annotation(commitRequest)) {
        return pending ? commit(handlers, transaction.startState, pending, null, null) : null;
    }
    if (!transaction.docChanged) return null;
    if (transaction.isUserEvent('input.type.compose')) return keepComposing(transaction, pending);
    if (pending) return commit(handlers, transaction.startState, pending, transaction.changes, deleteDirection(transaction));
    return null;
}

export function commitSuggestingComposition(view: EditorView) {
    if (view.state.field(pendingComposition, false)) view.dispatch({ annotations: commitRequest.of(true) });
}

export function compositionTracking(): Extension {
    let timer: ReturnType<typeof setTimeout> | undefined;
    const commitNow = (view: EditorView) => {
        clearTimeout(timer);
        if (view.compositionStarted) return;
        commitSuggestingComposition(view);
    };
    const commitSoon = (view: EditorView) => {
        clearTimeout(timer);
        timer = setTimeout(() => commitNow(view), COMMIT_DELAY_MS);
    };
    return [
        pendingComposition,
        EditorView.domEventHandlers({
            compositionstart() {
                clearTimeout(timer);
                return false;
            },
            compositionend(_event, view) {
                commitSoon(view);
                return false;
            },
            blur(_event, view) {
                commitNow(view);
                return false;
            }
        }),
        Prec.highest(
            EditorView.domEventHandlers({
                keydown(event, view) {
                    if (!event.isComposing && event.keyCode !== IME_KEY_CODE) commitNow(view);
                    return false;
                },
                mousedown(_event, view) {
                    commitNow(view);
                    return false;
                }
            })
        )
    ];
}
