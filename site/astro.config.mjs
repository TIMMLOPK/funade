// @ts-check
import { defineConfig } from 'astro/config';
import starlight from '@astrojs/starlight';

// https://astro.build/config
export default defineConfig({
	integrations: [
		starlight({
			title: 'Funade',
			description: 'Deploy to a server you own. One command.',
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
						{ label: 'Getting started', slug: 'guides/getting-started' },
						{ label: 'Deploying', slug: 'guides/deploying' },
						{ label: 'When a deploy fails', slug: 'guides/failures' },
						{ label: 'Using Funade with agents', slug: 'guides/agents' },
					],
				},
				{
					label: 'Reference',
					items: [
						{ label: 'Commands', slug: 'reference/commands' },
						{ label: 'Replies', slug: 'reference/replies' },
						{ label: 'Configuration', slug: 'reference/configuration' },
					],
				},
			],
		}),
	],
});
