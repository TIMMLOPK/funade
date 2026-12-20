import { readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const root = resolve(process.cwd(), '..');

export interface RegistryFile {
	path: string;
	type: string;
	target: string;
}

export interface RegistryEntry {
	name: string;
	type: string;
	title: string;
	description: string;
	files: RegistryFile[];
}

export function registry(): { name: string; homepage: string; items: RegistryEntry[] } {
	return JSON.parse(readFileSync(join(root, 'registry/registry.json'), 'utf8'));
}

export function item(entry: RegistryEntry) {
	return {
		$schema: 'https://ui.shadcn.com/schema/registry-item.json',
		...entry,
		files: entry.files.map((file) => ({ ...file, content: readFileSync(join(root, file.path), 'utf8') })),
	};
}
