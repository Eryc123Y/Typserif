import { EditorState, Prec, type Extension } from '@codemirror/state';
import { EditorView, keymap } from '@codemirror/view';
import { compositionTracking, filterComposition } from './suggesting-composition';
import { deleteDirection, editBetween, isRemoteSync, keepCaret, type SuggestingHandlers } from './suggesting-edits';

export type { CapturedEdit, DeleteDirection, SuggestingHandlers } from './suggesting-edits';
export { commitSuggestingComposition } from './suggesting-composition';

function textOffsetInWidget(widget: HTMLElement, event: MouseEvent) {
    const ownerDocument = widget.ownerDocument as Document & {
        caretPositionFromPoint?: (x: number, y: number) => { offsetNode: Node; offset: number } | null;
    };
    let node: Node | null = null;
    let offset = 0;
    const position = ownerDocument.caretPositionFromPoint?.(event.clientX, event.clientY);
    if (position) {
        node = position.offsetNode;
        offset = position.offset;
    } else {
        const range = ownerDocument.caretRangeFromPoint?.(event.clientX, event.clientY);
        if (range) {
            node = range.startContainer;
            offset = range.startOffset;
        }
    }
    if (!node || !widget.contains(node)) return widget.textContent?.length ?? 0;
    const measured = ownerDocument.createRange();
    measured.setStart(widget, 0);
    measured.setEnd(node, offset);
    return measured.toString().length;
}

function editFilter(handlers: SuggestingHandlers) {
    return EditorState.transactionFilter.of((transaction) => {
        const composition = filterComposition(transaction, handlers);
        if (composition) return composition;
        if (!transaction.docChanged || isRemoteSync(transaction)) return transaction;
        const edit = editBetween(transaction.startState.doc, transaction.changes, deleteDirection(transaction));
        if (!edit || edit.original === edit.replacement) return [];
        const cursor = handlers.onEdit(edit, transaction.startState);
        if (cursor === null) return [];
        const position = Math.max(0, Math.min(cursor, transaction.startState.doc.length));
        return [{ selection: { anchor: position }, scrollIntoView: true, annotations: keepCaret.of(true) }];
    });
}

function caretKeys(handlers: SuggestingHandlers) {
    return Prec.high(
        keymap.of([
            { key: 'ArrowLeft', run: (view) => handlers.onMoveCaret(-1, view.state) },
            { key: 'ArrowRight', run: (view) => handlers.onMoveCaret(1, view.state) },
            { key: 'Backspace', run: (view) => handlers.onDeleteInside('backward', view.state) },
            { key: 'Delete', run: (view) => handlers.onDeleteInside('forward', view.state) }
        ])
    );
}

function widgetClicks(handlers: SuggestingHandlers) {
    return EditorView.domEventHandlers({
        mousedown(event, view) {
            const widget = (event.target as HTMLElement | null)?.closest<HTMLElement>('.cm-suggestion-insert');
            const suggestionId = widget?.dataset.suggestionId;
            if (!widget || !suggestionId) return false;
            const position = handlers.onPlaceCaret(suggestionId, textOffsetInWidget(widget, event), view.state);
            if (position === null) return false;
            event.preventDefault();
            view.dispatch({ selection: { anchor: position }, annotations: keepCaret.of(true) });
            view.focus();
            return true;
        }
    });
}

function selectionWatcher(handlers: SuggestingHandlers) {
    return EditorView.updateListener.of((update) => {
        if (!update.selectionSet) return;
        if (update.transactions.some((transaction) => transaction.annotation(keepCaret))) return;
        handlers.onSelectionMoved();
    });
}

export function suggestingInput(handlers: SuggestingHandlers): Extension {
    return [editFilter(handlers), compositionTracking(), caretKeys(handlers), widgetClicks(handlers), selectionWatcher(handlers)];
}
