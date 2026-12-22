import type { GrowthStep } from "./scene";

// One character is one art pixel and "." is see-through.
export const CROP_COLORS: Record<string, string> = {
	s: "#3f8a2e",
	l: "#6fbf45",
	m: "#57a83a",
	r: "#e0513c",
	k: "#b8962e",
	y: "#f0cf5a",
	w: "#fff2a8",
	d: "#5c3a1c",
	c: "#b5803f",
	g: "#e9c34a",
};

const PLANT = [
	"..l..",
	".ls..",
	"..sl.",
	"mms..",
	"..smm",
	"..s..",
	"..s..",
	"..s..",
];
const plant = (height: number, ...flower: string[]) => [
	...flower,
	...PLANT.slice(0, height),
];

const WHEAT = [
	"..w..",
	".yyy.",
	".yyy.",
	".yyy.",
	"..k..",
	"..k..",
	"..k..",
	"..k..",
	"..k..",
	"..k..",
];
const CRATE = [".gggg.", "dggggd", "dccccd", "dccccd", "dccccd", "dddddd"];

export const CROPS: Record<GrowthStep, string[]> = {
	triage: plant(1),
	verify: plant(2),
	implement: plant(3),
	"browser-check": plant(4),
	simplify: plant(5),
	review: plant(6),
	judge: plant(7),
	fix: plant(8),
	"final-browser-check": plant(8, "..r.."),
	"draft-pr": plant(8, ".rrr."),
	summary: plant(8, ".rrr.", ".rrr."),
	drafted: WHEAT,
	"ready-for-merge": CRATE,
};
