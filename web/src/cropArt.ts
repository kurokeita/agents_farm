import type { GrowthStep } from "./scene";

export type Crop = { rows: string[]; fruit?: string };

// One character is one art pixel and "." is see-through. "f" takes the crop's own fruit color.
// An empty comment after a first row stops the formatter from joining the rows.
export const CROP_COLORS: Record<string, string> = {
	s: "#3f7d2c",
	l: "#5da83c",
	h: "#8fd05a",
	k: "#8a6136",
	r: "#d8402f",
	q: "#f0705a",
	w: "#c48a4a",
	d: "#7d4f25",
	o: "#4a2c14",
	y: "#f2c14e",
};

const SPROUT = [
	"..h..", //
	"..l..",
	"..s..",
];
const SEEDLING = [
	"hl.lh", //
	".lsl.",
	"..s..",
	"..s..",
];
const YOUNG = [
	"...h...", //
	".hlsl..",
	"...slh.",
	"hl.s...",
	".lls...",
	"...s...",
	"...s...",
];
const TALL = [
	"....h....",
	"..hlsl...",
	"....slh..",
	".hl.s....",
	"..llsl...",
	"....sllh.",
	"hll.s....",
	".llls....",
	"....s....",
	"....s....",
];
const BUSHY = [
	".....h.....",
	"...hlslh...",
	"..hllsll...",
	"....lslllh.",
	".hlllsl....",
	"..lllslll..",
	"....lsllllh",
	"hllllsll...",
	".llllsllll.",
	"...llsll...",
	".....s.....",
	".....s.....",
];
const FULL = [
	"......kh.....",
	"....hlklh....",
	"..hllfkll....",
	"...llfklllh..",
	".hlll.kllffl.",
	"..lffllllffl.",
	"..lffllkll...",
	"hllllllklllh.",
	".lllffl.llll.",
	"..llffllllffh",
	"hlllllklllffl",
	".lll.lkllll..",
	"......k......",
	"......k......",
];
const OPEN_CRATE = [
	"......h....h.....",
	"...qr.srqr.sqr...",
	"..qrrrqrrrrqrrr..",
	".orrrrrrrrrrrrro.",
	"ooooooooooooooooo",
	"owwwwwwwwwwwwwwwo",
	"odddddddddddddddo",
	"owwwwwwwwwwwwwwwo",
	"odddddddddddddddo",
	"owwwwwwwwwwwwwwwo",
	"ooooooooooooooooo",
];
const CLOSED_CRATE = [
	"......yy.yy......",
	".....y..y..y.....",
	"......yyyyy......",
	"ooooooooyoooooooo",
	"owwwwwwwywwwwwwwo",
	"ooooooooyoooooooo",
	"owdwwwwwywwwwwdwo",
	"owwdwwwwywwwwdwwo",
	"oyyyyyyyyyyyyyyyo",
	"owwwwdwwywwdwwwwo",
	"owwwwwdwywdwwwwwo",
	"owwwwwwdydwwwwwwo",
	"ooooooooooooooooo",
];

export const CROPS: Record<GrowthStep, Crop> = {
	triage: { rows: SPROUT },
	verify: { rows: SEEDLING },
	implement: { rows: YOUNG },
	"browser-check": { rows: TALL },
	simplify: { rows: BUSHY },
	review: { rows: FULL, fruit: CROP_COLORS.l },
	judge: { rows: FULL, fruit: "#d9e8a0" },
	fix: { rows: FULL, fruit: "#ffe45c" },
	"final-browser-check": { rows: FULL, fruit: "#2f6b27" },
	"draft-pr": { rows: FULL, fruit: "#f08a2c" },
	summary: { rows: FULL, fruit: CROP_COLORS.r },
	drafted: { rows: OPEN_CRATE },
	"ready-for-merge": { rows: CLOSED_CRATE },
};
