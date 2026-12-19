import type { CompletionContext, CompletionSource } from '@codemirror/autocomplete';
import type { Extension } from '@codemirror/state';
import { latex, latexCompletionSource } from 'codemirror-lang-latex';

const LATEX_AUTO_CLOSE_TAGS = true;

export function latexEditorExtensions(): Extension[] {
    return [
        latex({
            autoCloseTags: LATEX_AUTO_CLOSE_TAGS,
            autoCloseBrackets: false,
            enableLinting: true,
            enableTooltips: true,
            // Editor.svelte mounts one autocompletion override list shared by LaTeX and snippets.
            enableAutocomplete: false,
            fileName: 'main.tex'
        })
    ];
}

export function latexCompletions(isSuppressed?: (context: CompletionContext) => boolean): CompletionSource {
    const source = latexCompletionSource(LATEX_AUTO_CLOSE_TAGS);
    return (context) => (isSuppressed?.(context) ? null : source(context));
}
