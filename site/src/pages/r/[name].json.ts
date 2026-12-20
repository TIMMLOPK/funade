import type { APIRoute, GetStaticPaths } from 'astro';
import { item, registry, type RegistryEntry } from '../../registry';

export const getStaticPaths: GetStaticPaths = () =>
	registry().items.map((entry) => ({ params: { name: entry.name }, props: { entry } }));

export const GET: APIRoute = ({ props }) =>
	new Response(JSON.stringify(item(props.entry as RegistryEntry), null, 2), {
		headers: { 'Content-Type': 'application/json' },
	});
