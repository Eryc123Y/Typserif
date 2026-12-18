<script lang="ts">
    import { modalCancelClass } from '#lib/ts/ui/modal';
    import Icon from '@iconify/svelte/dist/OfflineIcon.svelte';
    import { onMount, untrack } from 'svelte';
    import Modal from '../Modal.svelte';
    import ServerTemplateTag from './ServerTemplateTag.svelte';
    import TemplateThumbnail from './TemplateThumbnail.svelte';
    import TemplateAuthorsEditor from './TemplateAuthorsEditor.svelte';
    import { focusOnMount } from '#lib/ts/ui/focus-on-mount';
    import {
        categoryLabel,
        fetchTemplateLayout,
        isServerTemplate,
        packageSpec,
        templateTitle,
        universeUrl,
        type CreatedKind,
        type Template,
        type TemplateLayout
    } from '#lib/ts/drive/templates';
    import { loadSavedAuthors, saveAuthors, type TemplateAuthor } from '#lib/ts/integrations/orcid';

    let { template, oncreate, onclose }: {
        template: Template;
        oncreate: (title: string, authors: TemplateAuthor[], kind?: CreatedKind) => Promise<void>;
        onclose: () => void;
    } = $props();

    const kindOptions: { value: CreatedKind; label: string }[] = [
        { value: 'document', label: 'Document' },
        { value: 'project', label: 'Project' }
    ];

    let title = $state(untrack(() => templateTitle(template)));
    let layout = $state<TemplateLayout | null>(null);
    let kind = $state<CreatedKind | undefined>(undefined);
    let leftOutFiles = $derived(layout && kind === 'document' ? layout.files - 1 : 0);

    onMount(async () => {
        try {
            layout = await fetchTemplateLayout(template);
            kind = layout.default_kind;
        } catch {
            layout = null;
        }
    });
    let authors = $state<TemplateAuthor[]>(loadSavedAuthors());
    let creating = $state(false);
    let problem = $state('');

    async function create(event: SubmitEvent) {
        event.preventDefault();
        if (!title.trim() || creating) return;
        creating = true;
        problem = '';
        const namedAuthors = authors.filter((author) => author.name.trim());
        saveAuthors(namedAuthors);
        try {
            await oncreate(title.trim(), namedAuthors, kind);
        } catch (err) {
            problem = (err as Error).message;
            creating = false;
        }
    }
</script>

<Modal title={templateTitle(template)} icon="mdi:view-grid-plus-outline" width="max-w-2xl" {onclose}>
    <div class="grid gap-5 sm:grid-cols-[13rem_1fr]">
        <TemplateThumbnail {template} class="aspect-[3/4] w-full rounded-md border border-[var(--color-line)]" />

        <div class="flex min-w-0 flex-col gap-3">
            {#if isServerTemplate(template)}
                <div><ServerTemplateTag /></div>
            {/if}
            <p class="text-sm text-[var(--color-ink)]">{template.description}</p>

            <dl class="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1.5 text-xs">
                <dt class="text-[var(--color-ink-muted)]">Package</dt>
                <dd class="font-mono text-[var(--color-ink)]">{packageSpec(template)}</dd>
                {#if template.authors.length > 0}
                    <dt class="text-[var(--color-ink-muted)]">By</dt>
                    <dd class="text-[var(--color-ink)]">{template.authors.join(', ')}</dd>
                {/if}
                {#if template.categories.length > 0}
                    <dt class="text-[var(--color-ink-muted)]">Type</dt>
                    <dd class="text-[var(--color-ink)]">{template.categories.map(categoryLabel).join(', ')}</dd>
                {/if}
            </dl>

            {#if !isServerTemplate(template)}
                <a href={universeUrl(template)} target="_blank" rel="noopener noreferrer" class="flex items-center gap-1 self-start text-xs text-[var(--color-accent)] hover:underline">
                    View on Typst Universe <Icon icon="mdi:open-in-new" class="text-sm" />
                </a>
            {/if}

            <form id="template-create-form" onsubmit={create} class="mt-auto flex flex-col gap-1.5 pt-2 text-xs">
                <label for="template-title" class="font-medium text-[var(--color-ink-muted)]">Name</label>
                <input
                    id="template-title"
                    use:focusOnMount
                    bind:value={title}
                    maxlength="200"
                    class="rounded-md border border-[var(--color-line)] bg-[var(--color-surface)] px-3 py-2 text-sm text-[var(--color-ink)] focus:border-[var(--color-accent)] focus:outline-none"
                />
                {#if layout?.can_be_document}
                    <span class="mt-2 font-medium text-[var(--color-ink-muted)]">Create as</span>
                    <div class="flex self-start rounded-lg bg-[var(--color-surface-sunken)] p-0.5 font-medium" role="group" aria-label="Create as">
                        {#each kindOptions as option (option.value)}
                            <button
                                type="button"
                                onclick={() => (kind = option.value)}
                                aria-pressed={kind === option.value}
                                class="rounded-md px-3 py-1.5 transition {kind === option.value
                                    ? 'bg-[var(--color-surface)] text-[var(--color-ink)] shadow-sm'
                                    : 'text-[var(--color-ink-muted)] hover:text-[var(--color-ink)]'}"
                            >
                                {option.label}
                            </button>
                        {/each}
                    </div>
                    {#if leftOutFiles > 0}
                        <p class="text-[var(--color-ink-muted)]">
                            A document holds only the main file, so the template's {leftOutFiles === 1 ? 'other file is' : `${leftOutFiles} other files are`} left out.
                        </p>
                    {/if}
                {/if}
                <div class="mt-2">
                    <TemplateAuthorsEditor bind:authors />
                </div>
            </form>
        </div>
    </div>

    {#snippet footer()}
        {#if problem}
            <p class="mr-auto text-xs text-[var(--color-danger)]">{problem}</p>
        {/if}
        <button class={modalCancelClass} onclick={onclose}>
            Cancel
        </button>
        <button
            type="submit"
            form="template-create-form"
            disabled={!title.trim() || creating}
            class="flex items-center gap-1.5 rounded-md bg-[var(--color-accent)] px-3 py-1.5 text-xs font-medium text-white transition hover:opacity-90 disabled:opacity-50"
        >
            {#if creating}<Icon icon="mdi:loading" class="animate-spin text-sm" />{/if}
            {creating ? 'Creating...' : 'Create'}
        </button>
    {/snippet}
</Modal>
