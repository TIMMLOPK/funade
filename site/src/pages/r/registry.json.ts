import type { APIRoute } from 'astro';
import { registry } from '../../registry';

export const GET: APIRoute = () =>
	new Response(JSON.stringify(registry(), null, 2), {
		headers: { 'Content-Type': 'application/json' },
	});
