import { writable } from 'svelte/store';

export interface Toast {
    id: number;
    message: string;
    type: 'success' | 'error' | 'info';
}

let nextId = 0;

function createToastStore() {
    const { subscribe, update } = writable<Toast[]>([]);

    function show(message: string, type: Toast['type'] = 'info') {
        const id = nextId++;
        update(toasts => [...toasts, { id, message, type }]);
        setTimeout(() => {
            update(toasts => toasts.filter(t => t.id !== id));
        }, 3000);
    }

    function dismiss(id: number) {
        update(toasts => toasts.filter(t => t.id !== id));
    }

    return { subscribe, show, dismiss };
}

export const toasts = createToastStore();
