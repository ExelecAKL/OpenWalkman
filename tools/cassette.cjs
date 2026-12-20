// 1:1 High-Resolution Vector SVG Remaster of Sony's Metal Master 46
// Ceramic Composite cassette (from Sony Music Player APK), shared identically
// by the in-app Tape Deck (PC & Android) and the Android Cassette Widget.
const fs = require('node:fs');
const path = require('node:path');
const { Resvg } = require(require.resolve('@resvg/resvg-js', {
  paths: [path.join(__dirname, '../.tools/icon'), __dirname],
}));

const root = path.resolve(__dirname, '..');
const nativeDir = path.join(root, 'native');

const sonySvg = fs.readFileSync(path.join(root, '.reference/sony-wordmark.svg'), 'utf8');
const sonyPath = sonySvg.match(/\bd="([^"]+)"/)[1];

const fontCandidates = [
  'C:\\Windows\\Fonts\\arial.ttf',
  'C:\\Windows\\Fonts\\arialbd.ttf',
  path.join(nativeDir, 'assets/fonts/SSTBold.TTF'),
  path.join(nativeDir, 'assets/fonts/SSTMedium.TTF'),
  path.join(nativeDir, 'assets/fonts/SSTRg.TTF'),
].filter(p => fs.existsSync(p));

function renderSvg(svgText, width) {
  const resvg = new Resvg(svgText, {
    fitTo: width ? { mode: 'width', value: width } : { mode: 'original' },
    font: {
      fontFiles: fontCandidates,
      loadSystemFonts: false,
      defaultFontFamily: 'Arial',
    },
  });
  return resvg.render().asPng();
}

function writeFile(relPath, buf) {
  const full = path.join(nativeDir, relPath);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, buf);
}

// 1:1 Sony Metal Master dark gunmetal Phillips screw
function screw(cx, cy, r = 21) {
  return `
    <g transform="translate(${cx} ${cy})">
      <circle r="${r + 4}" fill="#8b8274" opacity="0.55"/>
      <circle r="${r + 1.5}" fill="#141311"/>
      <circle r="${r}" fill="url(#screwGrad)"/>
      <circle r="${r - 1.5}" fill="none" stroke="#ffffff" stroke-opacity="0.14" stroke-width="1"/>
      <g transform="rotate(14)">
        <rect x="-2.6" y="${-r * 0.56}" width="5.2" height="${r * 1.12}" rx="1.6" fill="#090807"/>
        <rect x="${-r * 0.56}" y="-2.6" width="${r * 1.12}" height="5.2" rx="1.6" fill="#090807"/>
        <circle r="3.4" fill="#090807"/>
      </g>
    </g>
  `;
}

// Subtle optical grid hatch inside the exact center of the Sony Metal Master window
function windowCenterGrid() {
  let out = '';
  for (let x = 550; x <= 604; x += 6) {
    out += `<line x1="${x}" y1="309" x2="${x}" y2="351" stroke="#c8beac" stroke-opacity="0.16" stroke-width="1.2"/>`;
  }
  for (let y = 311; y <= 349; y += 6) {
    out += `<line x1="546" y1="${y}" x2="608" y2="${y}" stroke="#c8beac" stroke-opacity="0.14" stroke-width="1"/>`;
  }
  return out;
}

// 1:1 Sony Metal Master black 3-spoke cassette reel hub (faithful to ic_audio_play_tape_reel_metal_master_00.jpg)
// Centered at (0, 0), radius 144 inside 320x320 viewBox.
function reelInnerMarkup() {
  let outerLugs = '';
  for (let i = 0; i < 6; i++) {
    const a = i * 60 + 18;
    outerLugs += `
      <g transform="rotate(${a})">
        <path d="M -9 -138 L 9 -138 L 13 -104 L -13 -104 Z" fill="#2f2c28" opacity="0.92"/>
        <line x1="-6" y1="-136" x2="-6" y2="-106" stroke="#524d46" stroke-opacity="0.45" stroke-width="1.6"/>
      </g>
    `;
  }
  let innerArcs = '';
  let whiteTabs = '';
  for (let i = 0; i < 3; i++) {
    const a = i * 120 - 30;
    // Sculpted dark molded triangular relief between outer ring and spindle
    innerArcs += `
      <g transform="rotate(${a + 60})">
        <path d="M -18 -96 Q 0 -106 18 -96 L 9 -62 Q 0 -66 -9 -62 Z" fill="#090807" stroke="#2c2925" stroke-width="1.5"/>
      </g>
    `;
    // Authentic crisp white-silver 3-spoke drive tabs radiating from center spindle
    whiteTabs += `
      <g transform="rotate(${a})">
        <path d="M -6.2 -54 L 6.2 -54 L 4.8 -16 L -4.8 -16 Z" rx="2" fill="url(#tabGrad)"/>
      </g>
    `;
  }
  return `
    <!-- Outer matte dark charcoal reel rim -->
    <circle r="142" fill="#12110f"/>
    <circle r="138" fill="none" stroke="#2d2a26" stroke-width="3.5"/>
    ${outerLugs}
    <!-- Molded mid-hub ring -->
    <circle r="102" fill="#1d1b18" stroke="#0c0b0a" stroke-width="3"/>
    <circle r="98" fill="none" stroke="#3b3731" stroke-opacity="0.45" stroke-width="1.6"/>
    ${innerArcs}
    <!-- Recessed inner drive collar -->
    <circle r="60" fill="#0d0c0a" stroke="#2b2824" stroke-width="2.2"/>
    ${whiteTabs}
    <!-- Center spindle bore -->
    <circle r="17" fill="#171513" stroke="#070605" stroke-width="2.5"/>
    <circle r="8" fill="#090807"/>
  `;
}

function buildReelSvg(angleDeg = 0) {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 320 320" width="320" height="320">
  <defs>
    <linearGradient id="tabGrad" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#f2efe9"/>
      <stop offset="55%" stop-color="#d4cfc5"/>
      <stop offset="100%" stop-color="#aba59a"/>
    </linearGradient>
  </defs>
  <g transform="translate(160 160) rotate(${angleDeg})">
    ${reelInnerMarkup()}
  </g>
</svg>`;
}

// Master 1:1 Sony Metal Master 46 Ceramic Composite SVG (exact 1155 x 720 proportions from tape.jpg!)
function buildCassetteShellSvg({ widgetMode = false, embedReels = false, reelAngle = 14 } = {}) {
  const embeddedReels = embedReels
    ? `
      <g transform="translate(380 330) rotate(${reelAngle}) scale(0.505)">${reelInnerMarkup()}</g>
      <g transform="translate(775 330) rotate(${reelAngle + 35}) scale(0.505)">${reelInnerMarkup()}</g>
    `
    : '';

  // For the Android Cassette Widget, blend a clean warm dark charcoal frosted footer scrim
  // ONLY over the lower trapezoid bay (leaving the ceramic upper shell, SONY Metal Master 46
  // typography, L-line, reels, and window 100% crisp and authentic!).
  const widgetOverlay = widgetMode
    ? `<rect x="0" y="492" width="1155" height="228" fill="url(#widgetFooterScrim)"/>`
    : '';

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1155 720" width="1155" height="720">
  <defs>
    <clipPath id="shellClip">
      <rect x="0" y="0" width="1155" height="720" rx="34"/>
    </clipPath>
    <!-- Authentic Sony Metal Master warm matte Ceramic Composite palette (#cbc2b4 -> #bdb3a4) -->
    <linearGradient id="ceramicShell" x1="0" y1="0" x2="0.15" y2="1">
      <stop offset="0%" stop-color="#cfc6b8"/>
      <stop offset="42%" stop-color="#c6bdb0"/>
      <stop offset="85%" stop-color="#beb4a6"/>
      <stop offset="100%" stop-color="#b4aa9b"/>
    </linearGradient>
    <linearGradient id="ceramicTrap" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#d5ccc0"/>
      <stop offset="10%" stop-color="#c8bfb2"/>
      <stop offset="88%" stop-color="#bfb5a7"/>
      <stop offset="100%" stop-color="#b3a99a"/>
    </linearGradient>
    <linearGradient id="windowInterior" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#0b0a09"/>
      <stop offset="28%" stop-color="#1d1a16"/>
      <stop offset="72%" stop-color="#171411"/>
      <stop offset="100%" stop-color="#090807"/>
    </linearGradient>
    <linearGradient id="reelBevel" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#9e9485"/>
      <stop offset="50%" stop-color="#c5bcb0"/>
      <stop offset="100%" stop-color="#dfd7ca"/>
    </linearGradient>
    <linearGradient id="tabGrad" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#f2efe9"/>
      <stop offset="55%" stop-color="#d4cfc5"/>
      <stop offset="100%" stop-color="#aba59a"/>
    </linearGradient>
    <radialGradient id="screwGrad" cx="38%" cy="34%" r="65%">
      <stop offset="0%" stop-color="#3c3833"/>
      <stop offset="55%" stop-color="#211f1c"/>
      <stop offset="100%" stop-color="#11100e"/>
    </radialGradient>
    <linearGradient id="widgetFooterScrim" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#121318" stop-opacity="0"/>
      <stop offset="30%" stop-color="#111217" stop-opacity="0.78"/>
      <stop offset="100%" stop-color="#0d0e13" stop-opacity="0.95"/>
    </linearGradient>
  </defs>

  <g clip-path="url(#shellClip)">
    <!-- Primary Matte Ceramic Composite Shell -->
    <rect x="0" y="0" width="1155" height="720" rx="34" fill="url(#ceramicShell)"/>

    <!-- Subtle top highlight lip & molded outer ceramic edge chamfer -->
    <rect x="2" y="2" width="1151" height="716" rx="32" fill="none" stroke="#efe9de" stroke-opacity="0.65" stroke-width="2.5"/>
    <rect x="5" y="5" width="1145" height="710" rx="29" fill="none" stroke="#8f8576" stroke-opacity="0.32" stroke-width="1.5"/>

    <!-- Subtle ceramic perimeter shadow seam on left/right edges -->
    <line x1="12" y1="50" x2="12" y2="670" stroke="#9e9486" stroke-opacity="0.22" stroke-width="1.5"/>
    <line x1="1143" y1="50" x2="1143" y2="670" stroke="#9e9486" stroke-opacity="0.22" stroke-width="1.5"/>

    <!-- 4 Corner Phillips Screws (1:1 exact positions) -->
    ${screw(38, 42, 21)}
    ${screw(1117, 42, 21)}
    ${screw(38, 678, 21)}
    ${screw(1117, 678, 21)}

    <!-- Top-Left: Exact Sony Metal Master Helvetica "A" -->
    <text x="68" y="114" font-family="Arial" font-weight="400" font-size="82" fill="#5b5145">A</text>

    <!-- Top-Right: Authentic SONY Vector Wordmark (1:1 exact scale & placement) -->
    <g transform="translate(862 40) scale(0.155)">
      <path d="${sonyPath}" fill="#594f43"/>
    </g>

    <!-- Top-Right: Exact Helvetica "Metal Master 46" & "TYPE IV (METAL) POSITION" -->
    <text x="1060" y="127" text-anchor="end" font-family="Arial" font-weight="700" font-size="47" fill="#584e42" letter-spacing="-0.8">Metal Master 46</text>
    <text x="1060" y="160" text-anchor="end" font-family="Arial" font-weight="400" font-size="24.5" fill="#5e5448" letter-spacing="0.4">TYPE IV (METAL) POSITION</text>

    <!-- Iconic 1:1 Single Thin L-Shaped Architectural Line pointing straight to the window -->
    <path d="M 1094 184 H 577.5 V 290" fill="none" stroke="#5d5347" stroke-width="3.6" stroke-linecap="square" stroke-linejoin="miter"/>

    <!-- Left & Right Recessed Reel Wells (exact centers: 380,330 & 775,330, r=72 inside r=83 bevel) -->
    <circle cx="380" cy="330" r="84" fill="url(#reelBevel)"/>
    <circle cx="380" cy="330" r="73" fill="#0d0c0a"/>

    <circle cx="775" cy="330" r="84" fill="url(#reelBevel)"/>
    <circle cx="775" cy="330" r="73" fill="#0d0c0a"/>

    <!-- Exact 1:1 Narrow Horizontal Pill Tape Window (centered at 577.5, 330, 216 x 54) -->
    <rect x="466" y="300" width="223" height="60" rx="30" fill="#9a9082" opacity="0.65"/>
    <rect x="469.5" y="303" width="216" height="54" rx="27" fill="url(#windowInterior)" stroke="#080706" stroke-width="2"/>
    <!-- Subtle inner metallic tape ribbon & central optical hatch grid -->
    <rect x="484" y="317" width="188" height="26" rx="4" fill="#181512" opacity="0.88"/>
    ${windowCenterGrid()}
    <!-- Delicate glossy smoked acrylic specular highlight -->
    <rect x="488" y="307" width="179" height="4.5" rx="2.2" fill="#ffffff" opacity="0.16"/>

    <!-- Exact 1:1 "CERAMIC COMPOSITE" centered directly beneath the narrow window -->
    <text x="577.5" y="388" text-anchor="middle" font-family="Arial" font-weight="400" font-size="20.5" fill="#5e5448" letter-spacing="1.0">CERAMIC COMPOSITE</text>

    ${embeddedReels}

    <!-- Sculpted Lower Ceramic Trapezoid Head Bridge (1:1 proportions & soft ceramic shadow) -->
    <path d="M 186 720 L 244 562 Q 252 542 276 542 H 879 Q 903 542 911 562 L 969 720 Z" fill="#8f8576" opacity="0.42" transform="translate(0 -4)"/>
    <path d="M 192 720 L 248 566 Q 256 548 278 548 H 877 Q 899 548 907 566 L 963 720 Z" fill="url(#ceramicTrap)"/>
    <path d="M 192 720 L 248 566 Q 256 548 278 548 H 877 Q 899 548 907 566 L 963 720" fill="none" stroke="#ece6db" stroke-opacity="0.72" stroke-width="2.4"/>

    <!-- Center Bridge Phillips Screw -->
    ${screw(577.5, 602, 18)}

    <!-- Exact Capstan & Alignment Guide Holes -->
    <circle cx="348" cy="666" r="24" fill="#141311" stroke="#998f80" stroke-width="3"/>
    <circle cx="807" cy="666" r="24" fill="#141311" stroke="#998f80" stroke-width="3"/>

    <rect x="434" y="638" width="46" height="40" rx="16" fill="#2a2723" stroke="#9c9283" stroke-width="2.5"/>
    <circle cx="457" cy="658" r="9.5" fill="#141311" stroke="#6d6459" stroke-width="2"/>
    <circle cx="457" cy="658" r="3" fill="#cfc6b8"/>

    <rect x="675" y="638" width="46" height="40" rx="16" fill="#2a2723" stroke="#9c9283" stroke-width="2.5"/>
    <circle cx="698" cy="658" r="9.5" fill="#141311" stroke="#6d6459" stroke-width="2"/>
    <circle cx="698" cy="658" r="3" fill="#cfc6b8"/>

    ${widgetOverlay}
  </g>
</svg>`;
}

// 1. Master In-App Cassette Shell (1:1 Metal Master 46 at crisp 1440px & 960px!)
const appShellSvg = buildCassetteShellSvg({ widgetMode: false, embedReels: false });
writeFile('assets/ui/cassette_shell.png', renderSvg(appShellSvg, 1440));
writeFile('assets-android/ui/cassette_shell.png', renderSvg(appShellSvg, 960));

// 2. 1:1 Sony Metal Master 3-Spoke Spinning Reel Sprite (PC + Android)
writeFile('assets/ui/cassette_reel.png', renderSvg(buildReelSvg(0), 320));
writeFile('assets-android/ui/cassette_reel.png', renderSvg(buildReelSvg(0), 256));

// 3. Identical Android Home Screen Cassette Widget Shell + Preview + 8 seamless 15-deg frames (120-deg symmetry!)
const widgetShellSvg = buildCassetteShellSvg({ widgetMode: true, embedReels: false });
writeFile('res/drawable-nodpi/widget_cassette_bg.png', renderSvg(widgetShellSvg, 760));

const widgetPreviewSvg = buildCassetteShellSvg({ widgetMode: true, embedReels: true, reelAngle: 14 });
writeFile('res/drawable-nodpi/widget_cassette_preview.png', renderSvg(widgetPreviewSvg, 760));

for (let i = 0; i < 8; i++) {
  const angle = i * 15.0; // 8 * 15 deg = 120 deg -> exact 3-spoke seamless infinite spin!
  writeFile(`res/drawable-nodpi/cassette_reel_${i}.png`, renderSvg(buildReelSvg(angle), 160));
}

// 4. Crisp luminous white SONY vector wordmark for Settings -> About Walkman (PC & Android)
const sonyWhiteSvg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1280 226" width="640" height="113"><path d="${sonyPath}" fill="#ffffff"/></svg>`;
const sonyWhitePng = renderSvg(sonyWhiteSvg, 640);
writeFile('assets/ui/sony_wordmark.png', sonyWhitePng);
writeFile('assets-android/ui/sony_wordmark.png', sonyWhitePng);

console.log('Remastered 1:1 Sony Metal Master 46 SVG cassette assets successfully!');
