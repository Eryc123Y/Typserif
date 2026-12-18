import { Annotation, type ChangeSet, type EditorState, type Text, type Transaction } from '@codemirror/state';
import { ySyncAnnotation, ySyncFacet } from 'y-codemirror.next';

export type DeleteDirection = 'backward' | 'forward' | null;

export interface CapturedEdit {
    from: number;
    to: number;
    original: string;
    replacement: string;
    direction: DeleteDirection;
}

export interface SuggestingHandlers {
    onEdit: (edit: CapturedEdit, state: EditorState) => number | null;
    onMoveCaret: (step: number, state: EditorState) => boolean;
    onDeleteInside: (direction: 'backward' | 'forward', state: EditorState) => boolean;
    onPlaceCaret: (suggestionId: string, offset: number, state: EditorState) => number | null;
    onSelectionMoved: () => void;
}

export const keepCaret = Annotation.define<boolean>();

export function isRemoteSync(transaction: Transaction) {
    return transaction.annotation(ySyncAnnotation) !== undefined;
}

export function notSentToCollaborators(state: EditorState) {
    const config = state.facet(ySyncFacet);
    return config ? [ySyncAnnotation.of(config)] : [];
}

export function deleteDirection(transaction: Transaction): DeleteDirection {
    if (transaction.isUserEvent('delete.backward')) return 'backward';
    if (transaction.isUserEvent('delete.forward')) return 'forward';
    return null;
}

export function editBetween(before: Text, changes: ChangeSet, direction: DeleteDirection): CapturedEdit | null {
    let from = Infinity;
    let to = -Infinity;
    let newFrom = Infinity;
    let newTo = -Infinity;
    changes.iterChangedRanges((fromA, toA, fromB, toB) => {
        from = Math.min(from, fromA);
        to = Math.max(to, toA);
        newFrom = Math.min(newFrom, fromB);
        newTo = Math.max(newTo, toB);
    });
    if (!Number.isFinite(from)) return null;
    const after = changes.apply(before);
    return { from, to, original: before.sliceString(from, to), replacement: after.sliceString(newFrom, newTo), direction };
}
