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
				'@fontsource/ibm-plex-sans/500.css',
				'./src/styles/theme.css',
			],
			expressiveCode: {
				themes: ['github-dark-dimmed', 'github-light'],
				styleOverrides: {
					borderRadius: '0.75rem',
					borderColor: 'var(--sl-color-gray-5)',
					codeBackground: 'var(--sl-color-gray-6)',
					codeFontSize: '0.875rem',
					frames: {
						frameBoxShadowCssValue: 'none',
						terminalBackground: 'var(--sl-color-gray-6)',
						terminalTitlebarBackground: 'var(--sl-color-gray-6)',
						terminalTitlebarBorderBottomColor: 'var(--sl-color-gray-5)',
						editorBackground: 'var(--sl-color-gray-6)',
						editorTabBarBackground: 'var(--sl-color-gray-6)',
						editorActiveTabBackground: 'var(--sl-color-black)',
						editorTabBarBorderBottomColor: 'var(--sl-color-gray-5)',
						editorActiveTabIndicatorTopColor: 'transparent',
						editorActiveTabIndicatorBottomColor: 'var(--sl-color-white)',
					},
				},
				defaultProps: { frame: 'code', wrap: true },
			},
			editLink: { baseUrl: 'https://github.com/TIMMLOPK/funade/edit/main/site/' },
			sidebar: [
				{
					label: 'Start here',
					items: [
						{ label: 'Getting started', slug: 'guides/getting-started' },
						{ label: 'How Funade works', slug: 'guides/concepts' },
						{ label: 'Move an existing app', slug: 'guides/existing-apps' },
					],
				},
				{
					label: 'Day to day',
					items: [
						{ label: 'Deploy, check and roll back', slug: 'guides/deploying' },
						{ label: 'When a deploy fails', slug: 'guides/failures' },
						{ label: 'Using an AI agent', slug: 'guides/agents' },
					],
				},
				{
					label: 'Your app',
					items: [
						{ label: 'compose.yaml', slug: 'apps/docker' },
						{ label: 'Domains and HTTPS', slug: 'apps/caddy' },
						{
							label: 'Starter files',
							collapsed: true,
							items: [
								{ label: 'All stacks', slug: 'apps/frameworks' },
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
					label: 'Reference',
					items: [
						{ label: 'Commands', slug: 'reference/commands' },
						{ label: 'Server settings', slug: 'reference/configuration' },
						{ label: 'JSON output', slug: 'reference/replies' },
						{ label: 'Starter file sources', slug: 'reference/registry' },
					],
				},
				{
					label: 'Compared with',
					collapsed: true,
					items: [
						{ label: 'Kamal', slug: 'compare/kamal' },
						{ label: 'Coolify', slug: 'compare/coolify' },
						{ label: 'Dokku', slug: 'compare/dokku' },
						{ label: 'Plain Docker Compose', slug: 'compare/docker' },
					],
				},
			],
		}),
	],
});
