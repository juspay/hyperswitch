import {toStore} from 'svelte/store';
import {page,navigating} from '$app/state';
// These components use $: statements, which do not track $app/state directly.
// Call during component initialisation. Only navigation emits, not replaceState,
// so a query string written by setQuery does not reset the input it came from.
export const pageStore=()=>toStore(()=>({url:page.url}));
export const navigatingStore=()=>toStore(()=>navigating.to?{to:navigating.to}:null);
