// Throwaway page for the wayfinder ticket "Try the installed app on a real phone" (#246).
// Run: node web/src/prototype/installed-app/server.mjs [port]   (Node 23.6+, which imports .ts)
// It has the manifest, the icons per hat and a service worker that caches only the page shell.
import { createServer } from "node:http";
import { crc32, deflateSync } from "node:zlib";
import {
	FARMHAND_COLORS,
	HATS,
	LOOKS,
	TRIM_COLORS,
} from "../../farmhandArt.ts";

const PORT = Number(process.argv[2] ?? 4599);
const VERSION = String(Date.now());
const GRASS = "#5d8c38";
const HAT_NAMES = Object.keys(HATS).filter((name) =>
	HATS[name].rows.some((row) => /[^.]/.test(row)),
);
const TALLEST = [...HAT_NAMES]
	.sort((a, b) => HATS[b].rows.length - HATS[a].rows.length)
	.slice(0, 6);

const hex = (color) => [1, 3, 5].map((i) => parseInt(color.slice(i, i + 2), 16));
const shade = (color, amount) =>
	`#${hex(color)
		.map((c) => Math.min(255, Math.max(0, c + amount)).toString(16).padStart(2, "0"))
		.join("")}`;

function png(size, paint) {
	const pixels = Buffer.alloc(size * size * 4);
	paint((x, y, color) => {
		if (x < 0 || y < 0 || x >= size || y >= size) return;
		pixels.set([...hex(color), 255], (y * size + x) * 4);
	});
	const raw = Buffer.alloc(size * (size * 4 + 1));
	for (let y = 0; y < size; y++)
		pixels.copy(raw, y * (size * 4 + 1) + 1, y * size * 4, (y + 1) * size * 4);
	const chunk = (type, data) => {
		const body = Buffer.concat([Buffer.from(type), data]);
		const out = Buffer.alloc(body.length + 8);
		out.writeUInt32BE(data.length, 0);
		body.copy(out, 4);
		out.writeUInt32BE(crc32(body), body.length + 4);
		return out;
	};
	const head = Buffer.alloc(13);
	head.writeUInt32BE(size, 0);
	head.writeUInt32BE(size, 4);
	head.set([8, 6, 0, 0, 0], 8);
	return Buffer.concat([
		Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]),
		chunk("IHDR", head),
		chunk("IDAT", deflateSync(raw)),
		chunk("IEND", Buffer.alloc(0)),
	]);
}

/** The duckling in its standing pose with the pick's hat: 16 by 18 art pixels, each drawn `scale` wide. */
function duckling(dot, pick, left, top, scale) {
	const [hatIndex, colorIndex] = pick.split("-").map(Number);
	const hat = HATS[HAT_NAMES[hatIndex]] ?? HATS["straw hat"];
	const color = hat.color ?? FARMHAND_COLORS[colorIndex] ?? FARMHAND_COLORS[0];
	const { colors, poses } = LOOKS.duckling;
	const grid = (rows, palette, ground) =>
		rows.forEach((row, y) =>
			[...row].forEach((pixel, x) => {
				if (!palette[pixel]) return;
				for (let i = 0; i < scale * scale; i++)
					dot(
						left + x * scale + (i % scale),
						top + (ground - rows.length + y) * scale + Math.floor(i / scale),
						palette[pixel],
					);
			}),
		);
	grid(poses.working, colors, 18);
	grid(
		hat.rows,
		{
			...TRIM_COLORS,
			c: color,
			d: shade(color, -46),
			l: shade(color, 51),
			r: FARMHAND_COLORS[(colorIndex + 3) % 8],
		},
		8,
	);
}

function appIcon(pick, size) {
	// A round mask keeps the inner 80%: the sprite's diagonal is about 24 art pixels.
	const scale = Math.floor((size * 0.8) / 24);
	return png(size, (dot) => {
		for (let i = 0; i < size * size; i++) dot(i % size, Math.floor(i / size), GRASS);
		duckling(dot, pick, (size - 16 * scale) >> 1, (size - 18 * scale) >> 1, scale);
	});
}

// The sprite is 18 rows and a tab icon is 16: no whole-pixel scale fits. Three ways out, to compare.
const FAVICONS = {
	cut: (pick) => png(16, (dot) => duckling(dot, pick, 0, -2, 1)), // loses the top 2 rows
	pad: (pick) => png(18, (dot) => duckling(dot, pick, 1, 0, 1)), // the browser scales 18 to 16
	double: (pick) => png(36, (dot) => duckling(dot, pick, 2, 0, 2)), // the same, drawn twice as large
};

const randomPick = () =>
	`${Math.floor(Math.random() * HAT_NAMES.length)}-${Math.floor(Math.random() * 8)}`;
const pickName = (pick) => {
	const [hat, color] = pick.split("-").map(Number);
	return `${HAT_NAMES[hat] ?? "straw hat"}${HATS[HAT_NAMES[hat]]?.color ? "" : `, color ${color}`}`;
};

const SW = `
const SHELL = "shell-v1";
self.addEventListener("install", (e) => {
	self.skipWaiting();
	e.waitUntil(caches.open(SHELL).then((c) => c.add("/")));
});
self.addEventListener("activate", (e) => e.waitUntil(self.clients.claim()));
self.addEventListener("fetch", (e) => {
	const url = new URL(e.request.url);
	if (url.pathname.startsWith("/api/")) return; // never cached
	const cached = () => caches.match(e.request, { ignoreSearch: url.pathname === "/" });
	e.respondWith(
		fetch(e.request, { signal: AbortSignal.timeout(5000) })
			.then((answer) => {
				if (!answer.ok) return cached().then((hit) => hit ?? answer);
				const copy = answer.clone();
				caches.open(SHELL).then((c) => c.put(e.request, copy));
				return answer;
			})
			.catch(cached),
	);
});
`;

const page = (pick, favicon, variant) => `<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1, viewport-fit=cover">
<title>Agents Farm</title>
<link rel="manifest" href="/manifest.webmanifest?pick=${pick}">
<link rel="apple-touch-icon" href="/icon/${pick}/180.png">
<link rel="icon" href="/favicon/${favicon}/${variant}.png">
<meta name="theme-color" content="${GRASS}">
<style>
	body { font: 15px/1.4 system-ui; margin: 0; padding: 16px; background: #f3ead8; color: #2d1a10; }
	dl { display: grid; grid-template-columns: auto 1fr; gap: 4px 12px; }
	dt { font-weight: 600; } dd { margin: 0; word-break: break-all; }
	img { image-rendering: pixelated; vertical-align: middle; }
	.strip { background: #fff; padding: 8px; } .strip.dark { background: #2b2b33; color: #fff; }
	.strip img { margin-right: 6px; }
	#notice { position: fixed; inset: 0; background: ${GRASS}; color: #fff; display: none;
		flex-direction: column; align-items: center; justify-content: center; gap: 16px; text-align: center; padding: 24px; }
	#notice.on { display: flex; }
	button { font: inherit; padding: 10px 24px; }
</style>
<h1><img src="/icon/${pick}/192.png" width="48" height="48" alt=""> Agents Farm</h1>
<p>Installed-app trial page. Build ${VERSION}.</p>
<dl>
	<dt>App's pick</dt><dd>${pick} (${pickName(pick)})</dd>
	<dt>Favicon's pick</dt><dd>${favicon} (${pickName(favicon)}), variant ${variant}</dd>
	<dt>Opened as</dt><dd id="mode">?</dd>
	<dt>Service worker</dt><dd id="sw">?</dd>
	<dt>Page came from</dt><dd id="from">?</dd>
	<dt>Factory</dt><dd id="ping">?</dd>
	<dt>Browser</dt><dd id="ua"></dd>
</dl>
<h2>The tallest hats at 16 px</h2>
${Object.keys(FAVICONS)
	.map(
		(name) => `<p>${name}: <a href="/?fav=${name}">use in the tab</a></p>
${["", " dark"]
	.map(
		(tone) =>
			`<div class="strip${tone}">${TALLEST.map((hat) => `<img src="/favicon/${HAT_NAMES.indexOf(hat)}-0/${name}.png" width="16" height="16" title="${hat}" alt="${hat}">`).join("")}</div>`,
	)
	.join("")}`,
	)
	.join("")}
<div id="notice"><h2 id="reason"></h2><button id="retry">Retry</button></div>
<script>
	const $ = (id) => document.getElementById(id);
	$("ua").textContent = navigator.userAgent;
	$("mode").textContent =
		matchMedia("(display-mode: standalone)").matches || navigator.standalone
			? "installed app (standalone)" : "browser tab";
	$("from").textContent = "${VERSION}" + " (the build that this page was served by)";
	if ("serviceWorker" in navigator) {
		navigator.serviceWorker.register("/sw.js").then(
			() => navigator.serviceWorker.ready.then((reg) => {
				$("sw").textContent = "active, " + (navigator.serviceWorker.controller ? "controls this page" : "will control the next load");
			}),
			(error) => { $("sw").textContent = "failed: " + error; },
		);
	} else $("sw").textContent = "not supported here";
	async function ping() {
		try {
			const answer = await fetch("/api/ping", { cache: "no-store", signal: AbortSignal.timeout(8000) });
			if (!answer.ok) throw new Error("HTTP " + answer.status);
			const { version } = await answer.json();
			$("ping").textContent = "answers, build " + version + ", at " + new Date().toLocaleTimeString();
			$("notice").classList.remove("on");
		} catch (error) {
			$("ping").textContent = "no answer: " + error;
			$("reason").textContent = navigator.onLine ? "The factory does not answer" : "No network";
			$("notice").classList.add("on");
		}
	}
	$("retry").onclick = ping;
	addEventListener("online", ping);
	document.addEventListener("visibilitychange", () => document.visibilityState === "visible" && ping());
	ping();
</script>
</html>`;

createServer((request, response) => {
	const url = new URL(request.url, "http://x");
	const cookie = /(?:^|; )pick=(\d+-\d)/.exec(request.headers.cookie ?? "")?.[1];
	console.log(
		new Date().toISOString().slice(11, 19),
		request.method,
		request.url,
		`cookie=${cookie ?? "none"}`,
		(request.headers["user-agent"] ?? "").slice(0, 120),
	);
	const send = (type, body, headers = {}) => {
		response.writeHead(200, { "content-type": type, "cache-control": "no-cache", ...headers });
		response.end(body);
	};
	const [, kind, pick, file] = url.pathname.split("/");
	if (url.pathname === "/") {
		const mine = cookie ?? randomPick();
		const variant = url.searchParams.get("fav") in FAVICONS ? url.searchParams.get("fav") : "pad";
		const hat = url.searchParams.get("hat") ?? "";
		return send("text/html", page(mine, /^\d+-\d$/.test(hat) ? hat : randomPick(), variant), {
			"set-cookie": `pick=${mine}; Max-Age=31536000; Path=/; SameSite=Lax`,
		});
	}
	if (url.pathname === "/sw.js") return send("text/javascript", SW);
	if (url.pathname === "/api/ping") return send("application/json", JSON.stringify({ version: VERSION }));
	if (url.pathname === "/manifest.webmanifest") {
		const mine = url.searchParams.get("pick") ?? "0-0";
		return send(
			"application/manifest+json",
			JSON.stringify({
				name: "Agents Farm",
				short_name: "Agents Farm",
				start_url: "/",
				display: "standalone",
				background_color: GRASS,
				theme_color: GRASS,
				icons: [192, 512].map((size) => ({
					src: `/icon/${mine}/${size}.png`,
					sizes: `${size}x${size}`,
					type: "image/png",
					purpose: "any maskable",
				})),
			}),
		);
	}
	if (kind === "icon" && /^\d+-\d$/.test(pick) && [180, 192, 512].includes(parseInt(file, 10)))
		return send("image/png", appIcon(pick, parseInt(file, 10)));
	if (kind === "favicon" && /^\d+-\d$/.test(pick) && file?.slice(0, -4) in FAVICONS)
		return send("image/png", FAVICONS[file.slice(0, -4)](pick));
	response.writeHead(404).end("not found");
}).listen(PORT, "127.0.0.1", () => console.log(`installed-app trial on http://127.0.0.1:${PORT}`));
