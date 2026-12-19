import { describe, test } from 'node:test';
import assert from 'node:assert/strict';
import { EditorState } from '@codemirror/state';
import { autocompletion, CompletionContext } from '@codemirror/autocomplete';
import { latexCompletions, latexEditorExtensions } from './latex';
import { snippetCompletions, snippetsStore } from './snippets';

describe('LaTeX editor autocompletion', () => {
	test('combines LaTeX extensions and autocompletion override without config conflict', () => {
		const state = EditorState.create({
			doc: '\\sec',
			extensions: [
				latexEditorExtensions(),
				autocompletion({ override: [snippetCompletions('latex'), latexCompletions()] })
			]
		});

		assert.equal(state.doc.toString(), '\\sec');
	});

	test('preserves built-in LaTeX completions and respects suppression', () => {
		const state = EditorState.create({
			doc: '\\sec',
			extensions: [latexEditorExtensions()]
		});

		const context = new CompletionContext(state, 4, true);
		const result = latexCompletions()(context);
		assert.ok(result && !('then' in result));
		assert.ok(result.options.some((option) => option.label === '\\section'));

		assert.equal(latexCompletions(() => true)(context), null);
	});

	test('keeps personal LaTeX snippet completions working alongside LaTeX extensions', () => {
		snippetsStore.set([
			{
				id: 'snip-1',
				account_id: 'acc-1',
				owner_name: null,
				name: 'Figure',
				shortcut: 'fig',
				body: '\\begin{figure}\n$1\n\\end{figure}',
				language: 'latex',
				can_edit: true
			}
		]);

		try {
			const state = EditorState.create({
				doc: 'fig',
				extensions: [
					latexEditorExtensions(),
					autocompletion({ override: [snippetCompletions('latex'), latexCompletions()] })
				]
			});

			const result = snippetCompletions('latex')(new CompletionContext(state, 3, false));
			assert.ok(result);
			assert.ok(result.options.some((option) => option.label === 'fig'));
		} finally {
			snippetsStore.set([]);
		}
	});
});
