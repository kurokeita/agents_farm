import { create } from "zustand";

export type Snapshot = {
	farm: { projects: unknown[] };
	inbox: unknown[];
};

type FarmState = Snapshot & {
	live: boolean;
};

export const useFarm = create<FarmState>(() => ({
	farm: { projects: [] },
	inbox: [],
	live: false,
}));
