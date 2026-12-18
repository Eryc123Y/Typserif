import { get } from 'svelte/store';
import { activeTeamStore } from '../account/workspace';
import type { TemplateAuthor } from '../integrations/orcid';

export interface Template {
    namespace: string;
    name: string;
    display_name?: string;
    version: string;
    description: string;
    authors: string[];
    categories: string[];
    disciplines: string[];
    keywords: string[];
    has_thumbnail: boolean;
    updated_at: number | null;
}

export interface CreatedItem {
    kind: 'document' | 'project';
    id: string;
    authors_filled?: boolean;
}

export type CreatedKind = CreatedItem['kind'];

export interface TemplateLayout {
    files: number;
    can_be_document: boolean;
    default_kind: CreatedKind;
}

export type TemplateSort = 'name' | 'recent';

export type TemplateSource = 'all' | 'server' | 'universe';

const UNIVERSE_NAMESPACE = 'preview';

const categoryLabels: Record<string, string> = {
    cv: 'CV',
    paper: 'Paper',
    thesis: 'Thesis',
    report: 'Report',
    presentation: 'Presentation',
    poster: 'Poster',
    flyer: 'Flyer',
    book: 'Book',
    office: 'Office',
    fun: 'Fun'
};

async function request<T>(url: string, method = 'GET', body?: unknown): Promise<T> {
    const res = await fetch(url, {
        method,
        headers: body === undefined ? undefined : { 'Content-Type': 'application/json' },
        body: body === undefined ? undefined : JSON.stringify(body)
    });
    if (!res.ok) throw new Error((await res.text().catch(() => '')) || 'Request failed');
    return res.json();
}

export const fetchUniverseTemplates = () => request<Template[]>('/api/templates');

export const fetchServerTemplates = () => request<Template[]>('/api/server-templates');

export const isServerTemplate = (template: Template) => template.namespace !== UNIVERSE_NAMESPACE;

export const packageSpec = (template: Template) => `@${template.namespace}/${template.name}:${template.version}`;

export function matchesSource(template: Template, source: TemplateSource) {
    return source === 'all' || isServerTemplate(template) === (source === 'server');
}

export function fetchTemplateLayout(template: Template) {
    const params = new URLSearchParams({ namespace: template.namespace, name: template.name, version: template.version });
    return request<TemplateLayout>(`/api/projects/from-template/layout?${params}`);
}

export const createFromTemplate = (template: Template, title: string, folderId: string | null, authors: TemplateAuthor[], kind?: CreatedKind) =>
    request<CreatedItem>('/api/projects/from-template', 'POST', {
        namespace: template.namespace,
        name: template.name,
        version: template.version,
        kind,
        title,
        folder_id: folderId ?? undefined,
        authors
    });

export function thumbnailUrl(template: Template) {
    const path = `${encodeURIComponent(template.name)}/${encodeURIComponent(template.version)}/thumbnail`;
    if (!isServerTemplate(template)) return `/api/templates/${path}`;
    const team = get(activeTeamStore);
    const workspace = team ? `?workspace=${encodeURIComponent(team.id)}` : '';
    return `/api/server-templates/${encodeURIComponent(template.namespace)}/${path}${workspace}`;
}

export function universeUrl(template: Template) {
    return `https://typst.app/universe/package/${encodeURIComponent(template.name)}`;
}

export function createdItemUrl(item: CreatedItem) {
    return item.kind === 'project' ? `/project/${item.id}` : `/doc/${item.id}`;
}

export function categoryLabel(category: string) {
    return categoryLabels[category] ?? category.charAt(0).toUpperCase() + category.slice(1).replace(/-/g, ' ');
}

export function readableName(name: string) {
    return name
        .split('-')
        .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
        .join(' ');
}

export function templateTitle(template: Template) {
    return template.display_name || readableName(template.name);
}

export function matchesQuery(template: Template, query: string) {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean);
    if (words.length === 0) return true;
    const haystack = [template.name, template.display_name ?? '', template.namespace, template.description, ...template.keywords, ...template.authors, ...template.categories, ...template.disciplines]
        .join(' ')
        .toLowerCase();
    return words.every((word) => haystack.includes(word));
}

export function sortTemplates(templates: Template[], sort: TemplateSort) {
    const sorted = [...templates];
    if (sort === 'recent') sorted.sort((left, right) => (right.updated_at ?? 0) - (left.updated_at ?? 0));
    else sorted.sort((left, right) => templateTitle(left).localeCompare(templateTitle(right)));
    return sorted;
}

export function categoryCounts(templates: Template[]) {
    const counts = new Map<string, number>();
    for (const template of templates) {
        for (const category of template.categories) counts.set(category, (counts.get(category) ?? 0) + 1);
    }
    return [...counts.entries()].sort((left, right) => right[1] - left[1]);
}
