const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const out = process.argv[2] || 'farm-scene.html';
const dist = fs.mkdtempSync(path.join(os.tmpdir(), 'farm-export-'));
execFileSync('pnpm', ['exec', 'vite', 'build', '--base', './', '--outDir', dist, '--emptyOutDir', '--assetsInlineLimit', '100000000'], { stdio: 'inherit' });

const asset = (file) => fs.readFileSync(path.join(dist, file), 'utf8');
const html = asset('index.html')
  .replace(/<title>.*?<\/title>/, '<title>agents_farm: farm scene design</title>')
  .replace(/<link rel="stylesheet"[^>]*href="\.\/([^"]+)"[^>]*>/g, (_, file) => `<style>${asset(file)}</style>`)
  .replace(/<script type="module"[^>]*src="\.\/([^"]+)"[^>]*><\/script>/g, (_, file) => `<script type="module">${asset(file).replace(/<\/script/g, '<\\/script')}</script>`);

if (/(src|href)="\.\//.test(html)) throw new Error('an asset was not inlined');
fs.writeFileSync(out, html);
console.log(`${out}: ${(html.length / 1048576).toFixed(1)} MiB`);
