// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

export default defineConfig({
	integrations: [
		starlight({
			title: 'Funade',
			description: 'Simple git push deploys for your own server.',
			social: [{ icon: 'github', label: 'GitHub', href: 'https://github.com/TIMMLOPK/funade' }],
			customCss: [
				'@fontsource/ibm-plex-sans/400.css',
				'@fontsource/ibm-plex-sans/400-italic.css',
				'@fontsource/ibm-plex-sans/600.css',
				'@fontsource/jetbrains-mono/400.css',
				'@fontsource/jetbrains-mono/700.css',
				'./src/styles/terminal.css',
			],
			expressiveCode: { themes: ['github-dark-dimmed', 'github-light'] },
			editLink: { baseUrl: 'https://github.com/TIMMLOPK/funade/edit/main/site/' },
			sidebar: [
				{
					label: 'Guides',
					items: [
						{ label: 'Concepts', slug: 'guides/concepts' },
						{ label: 'Getting started', slug: 'guides/getting-started' },
						{ label: 'Moving an existing app', slug: 'guides/existing-apps' },
						{ label: 'Deploying', slug: 'guides/deploying' },
						{ label: 'When a deploy fails', slug: 'guides/failures' },
						{ label: 'Using Funade with agents', slug: 'guides/agents' },
					],
				},
				{
					label: 'Docker, Caddy & Apps',
					items: [
						{ label: 'Docker Compose', slug: 'apps/docker' },
						{ label: 'Caddy & routing', slug: 'apps/caddy' },
						{
							label: 'App & framework guides',
							collapsed: true,
							items: [
								{ label: 'Overview', slug: 'apps/frameworks' },
								{ label: 'Next.js & Node.js', slug: 'apps/frameworks/node' },
								{ label: 'Vite & static sites', slug: 'apps/frameworks/static' },
								{ label: 'Python + Postgres', slug: 'apps/frameworks/python' },
								{ label: 'Go', slug: 'apps/frameworks/go' },
								{ label: 'Rust', slug: 'apps/frameworks/rust' },
								{ label: 'Workers & bots', slug: 'apps/frameworks/workers' },
							],
						},
					],
				},
				{
					label: 'Compare',
					items: [
						{ label: 'Funade vs Kamal', slug: 'compare/kamal' },
						{ label: 'Funade vs Coolify', slug: 'compare/coolify' },
						{ label: 'Funade vs Dokku', slug: 'compare/dokku' },
						{ label: 'Funade vs Docker Compose', slug: 'compare/docker' },
					],
				},
				{
					label: 'Reference',
					items: [
						{ label: 'Commands', slug: 'reference/commands' },
						{ label: 'Registry items', slug: 'reference/registry' },
						{ label: 'Replies', slug: 'reference/replies' },
						{ label: 'Configuration', slug: 'reference/configuration' },
					],
				},
			],
		}),
	],
});
