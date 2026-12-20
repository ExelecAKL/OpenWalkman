// Place the two unmodified paths from the supplied Walkman logo side by side.
const fs = require('node:fs');
const path = require('node:path');
const { Resvg } = require(require.resolve('@resvg/resvg-js', {
  paths: [path.join(__dirname, '../.tools/icon'), __dirname]
}));
const assets = path.join(__dirname, '../native/assets');
const input = fs.readFileSync(path.join(assets, 'mark.svg'), 'utf8');
const source = fs.readFileSync(process.argv[2] || path.join(__dirname,'../.reference/walkman-2000.svg'), 'utf8');
const [word, splash] = Array.from(source.matchAll(/<path\s+d="([^"]+)"/g), m => m[1]);
if (!splash || !input.includes(splash) || !word) throw Error('Unrecognized Walkman SVG');
const horizontal = input.replace('viewBox="0 0 1024 1024" width="1024" height="1024"',
  'viewBox="118 289 2592 452" width="864" height="151"').replace('</svg>', `
  <defs>
    <path id="word" d="${word}"/>
    <linearGradient id="foil" x1="0" y1="0" x2=".015" y2="1">
      <stop stop-color="#fff3b9"/><stop offset=".38" stop-color="#ffd67d"/>
      <stop offset=".50" stop-color="#cb8c30"/><stop offset=".73" stop-color="#f3bf62"/>
      <stop offset="1" stop-color="#ffeaa1"/>
    </linearGradient>
  </defs>
  <g transform="translate(995 -290) scale(12.45)" stroke-linejoin="round">
    <use xlink:href="#word" transform="translate(0 .38)" fill="#5d320a" stroke="#633409" stroke-width=".32"/>
    <use xlink:href="#word" fill="url(#foil)" stroke="url(#edge)" stroke-width=".25"/>
    <use xlink:href="#word" fill="none" stroke="url(#glint)" stroke-width=".14"/>
  </g>
</svg>`);
fs.writeFileSync(path.join(assets, 'header.svg'), horizontal);
fs.writeFileSync(path.join(assets, 'header.png'), new Resvg(horizontal).render().asPng());

