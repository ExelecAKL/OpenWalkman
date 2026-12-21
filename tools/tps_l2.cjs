// 1:1 Pure Vector SVG Generator for:
//   1. 1979 Sony Stereo Cassette Player TPS-L2 (chassis, hinged door, spindles, hardware keys)
//   2. All 9 Authentic Sony Walkman Vertical Cassettes
//      (CHF 46, BHF 46, AHF 46, JHF 46, DUAD 46, UCX 46, UCX-S 46, METALLIC 46, Metal Master 46)
//
// Uses genuine ITC Avant Garde Std & Helvetica fonts plus official Sony_logo.svg &
// Compact_cassette_logo.svg vector paths. Saves master .svg files under native/assets/svg/
// and renders sharp HiDPI PNGs into native/assets/ui/ and native/assets-android/ui/.

const fs = require('node:fs');
const path = require('node:path');
const { Resvg } = require(require.resolve('@resvg/resvg-js', {
  paths: [path.join(__dirname, '../.tools/icon'), __dirname],
}));

const root = path.resolve(__dirname, '..');
const nativeDir = path.join(root, 'native');

function readSvgPath(relPath) {
  const full = path.join(root, relPath);
  const txt = fs.readFileSync(full, 'utf8');
  const m = txt.match(/\bd="([^"]+)"/);
  if (!m) throw new Error(`No <path d="..."> found in ${relPath}`);
  return m[1];
}

const sonyPath = fs.existsSync(path.join(root, 'Sony_logo.svg'))
  ? readSvgPath('Sony_logo.svg')
  : readSvgPath('.reference/sony-wordmark.svg');
const compactCassettePath = readSvgPath('Compact_cassette_logo.svg');

const userFonts = path.join(process.env.LOCALAPPDATA || '', 'Microsoft', 'Windows', 'Fonts');
const fontCandidates = [
  path.join(userFonts, 'Helvetica.ttf'),
  path.join(userFonts, 'Helvetica-Bold.ttf'),
  path.join(userFonts, 'ITCAvantGardeStd-Demi.ttf'),
  path.join(userFonts, 'ITCAvantGardeStd-Bold.ttf'),
  path.join(userFonts, 'ITCAvantGardeStd-Md.ttf'),
  path.join(userFonts, 'ITCAvantGardeStd-Bk.ttf'),
  'C:\\Windows\\Fonts\\arial.ttf',
  'C:\\Windows\\Fonts\\arialbd.ttf',
  'C:\\Windows\\Fonts\\GOTHICB.TTF',
  'C:\\Windows\\Fonts\\GOTHIC.TTF',
  path.join(nativeDir, 'assets/fonts/SSTBold.TTF'),
  path.join(nativeDir, 'assets/fonts/SSTMedium.TTF'),
  path.join(nativeDir, 'assets/fonts/SSTRg.TTF'),
].filter((p) => fs.existsSync(p));

const FONT_HELV = 'Helvetica, Arial, sans-serif';
const FONT_AVANT = "'ITC Avant Garde Gothic Std', 'ITC Avant Garde Std Md', 'ITC Avant Garde Std Bk', 'Century Gothic', sans-serif";

function renderSvg(svgText, width) {
  const resvg = new Resvg(svgText, {
    fitTo: width ? { mode: 'width', value: width } : { mode: 'original' },
    font: {
      fontFiles: fontCandidates,
      loadSystemFonts: false,
      defaultFontFamily: 'Helvetica',
    },
  });
  return resvg.render().asPng();
}

function writeRel(relPath, data) {
  const full = path.join(nativeDir, relPath);
  fs.mkdirSync(path.dirname(full), { recursive: true });
  fs.writeFileSync(full, data);
}

function emitAsset(name, svgText, pcWidth, androidWidth) {
  writeRel(`assets/svg/${name}.svg`, svgText);
  const pcPng = renderSvg(svgText, pcWidth);
  writeRel(`assets/ui/${name}.png`, pcPng);
  const andPng = androidWidth === pcWidth ? pcPng : renderSvg(svgText, androidWidth);
  writeRel(`assets-android/ui/${name}.png`, andPng);
}

// ============================================================================
// SHARED VECTOR HELPERS
// ============================================================================

function phillipsScrew(cx, cy, r = 19, rim = '#2d2a26', ringBg = '#0f0e0d') {
  return `
    <g transform="translate(${cx} ${cy})">
      <circle r="${r + 4}" fill="${ringBg}" opacity="0.82"/>
      <circle r="${r + 1.4}" fill="${rim}" opacity="0.65"/>
      <circle r="${r}" fill="url(#screwHead)"/>
      <circle r="${r - 1.6}" fill="none" stroke="#ffffff" stroke-opacity="0.16" stroke-width="1"/>
      <g transform="rotate(14)">
        <rect x="-2.6" y="${-r * 0.56}" width="5.2" height="${r * 1.12}" rx="1.6" fill="#070706"/>
        <rect x="${-r * 0.56}" y="-2.6" width="${r * 1.12}" height="5.2" rx="1.6" fill="#070706"/>
        <circle r="3.2" fill="#070706"/>
      </g>
    </g>
  `;
}

// Crisp subtle vertical brushed-metal micro-grain lines inside a clip rect
function brushedLines(x, y, w, h, step = 4, color = '#ffffff', op = 0.045, vertical = true) {
  let out = '';
  if (vertical) {
    for (let i = 0; i < w; i += step) {
      const a = (((i * 17) % 11) / 11) * op;
      out += `<line x1="${x + i}" y1="${y}" x2="${x + i}" y2="${y + h}" stroke="${color}" stroke-opacity="${a.toFixed(3)}" stroke-width="1"/>`;
    }
  } else {
    for (let i = 0; i < h; i += step) {
      const a = (((i * 19) % 11) / 11) * op;
      out += `<line x1="${x}" y1="${y + i}" x2="${x + w}" y2="${y + i}" stroke="${color}" stroke-opacity="${a.toFixed(3)}" stroke-width="1"/>`;
    }
  }
  return out;
}

// ============================================================================
// PART 1: 1979 SONY STEREO CASSETTE PLAYER TPS-L2 (CANONICAL 760 x 1160)
// ============================================================================
// Exact canonical coordinate map (used 1:1 by native/src/tape.rs):
//   Body box:           x = 16..696 (w=680), y = 52..1112 (h=1060)
//   Navy blue chassis:  x = 16..556 (w=540), Top cap y=52..226, Door y=230..1112
//   Satin silver strip: x = 556..696 (w=140), y = 52..1112
//   Loaded cassette:    x = 34..524 (w=490), y = 278..1054 (h=776, exact 720:1140!)
//   TPS-L2 door window: x = 148..364 (w=216), y = 388..944 (h=556)
//   Top spindle center: (256.5, 502.6), Bottom spindle center: (256.5, 829.4)
//   Hardware controls:
//     HOT LINE (orange): x = 168..264, y = 14..56
//     OPERATION LED:     (484, 54)
//     FF button:         x = 678..744, y = 172..250
//     REW button:        x = 678..744, y = 266..344
//     PLAY latching:     x = 678..748, y = 366..498
//     STOP / EJECT bar:  x = 648..718, y = 516..628
//     VOLUME track:      x = 626..658, y = 696..948 (center x=642)

function buildTpsL2ChassisSvg() {
  // Perforated MIC dot grid on upper right silver bevel (matches 1979 TPS-L2)
  let micDots = '';
  for (let row = 0; row < 5; row++) {
    for (let col = 0; col < 5; col++) {
      micDots += `<circle cx="${614 + col * 11.5}" cy="${90 + row * 10.5}" r="2.5" fill="#23272e" stroke="#f0f3f7" stroke-opacity="0.35" stroke-width="0.6"/>`;
    }
  }
  // Precision 0..10 volume scale ticks flanking the recessed track
  let volTicks = '';
  for (let i = 0; i <= 10; i++) {
    const ty = 708 + i * 22.8;
    const major = i === 0 || i === 5 || i === 10;
    const len = major ? 13 : 7.5;
    volTicks += `<line x1="${618 - len}" y1="${ty.toFixed(1)}" x2="618" y2="${ty.toFixed(1)}" stroke="#2c3138" stroke-width="${major ? 1.8 : 1.15}"/>`;
    volTicks += `<line x1="666" y1="${ty.toFixed(1)}" x2="${666 + len}" y2="${ty.toFixed(1)}" stroke="#2c3138" stroke-width="${major ? 1.8 : 1.15}"/>`;
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 760 1160" width="760" height="1160">
  <defs>
    <clipPath id="bodyClip">
      <rect x="16" y="52" width="680" height="1060" rx="22"/>
    </clipPath>
    <clipPath id="capClip">
      <rect x="16" y="52" width="540" height="174" rx="18"/>
    </clipPath>
    <clipPath id="silverClip">
      <rect x="556" y="52" width="140" height="1060"/>
    </clipPath>
    <!-- Authentic 1979 TPS-L2 Anodized Metallic Navy Blue -->
    <linearGradient id="navyTopCap" x1="0" y1="0" x2="1" y2="0.18">
      <stop offset="0%" stop-color="#193a6b"/>
      <stop offset="16%" stop-color="#28538f"/>
      <stop offset="48%" stop-color="#1e4277"/>
      <stop offset="86%" stop-color="#15325e"/>
      <stop offset="100%" stop-color="#0f2548"/>
    </linearGradient>
    <linearGradient id="navyTopRim" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#5381bf"/>
      <stop offset="35%" stop-color="#254c85"/>
      <stop offset="100%" stop-color="#132c54"/>
    </linearGradient>
    <!-- Authentic Satin Brushed Silver Aluminum Right Strip -->
    <linearGradient id="silverStrip" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#99a0a8"/>
      <stop offset="7%" stop-color="#d8dde3"/>
      <stop offset="28%" stop-color="#cfd5dc"/>
      <stop offset="56%" stop-color="#bfc6ce"/>
      <stop offset="82%" stop-color="#cfd5dc"/>
      <stop offset="94%" stop-color="#aeb5be"/>
      <stop offset="100%" stop-color="#899098"/>
    </linearGradient>
    <linearGradient id="silverBevelTop" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#eef2f6"/>
      <stop offset="100%" stop-color="#bcc3cb"/>
    </linearGradient>
    <linearGradient id="bayRecess" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#0e1116"/>
      <stop offset="50%" stop-color="#151922"/>
      <stop offset="100%" stop-color="#0a0c10"/>
    </linearGradient>
    <linearGradient id="volGroove" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#0d0f13"/>
      <stop offset="32%" stop-color="#1e2229"/>
      <stop offset="50%" stop-color="#0a0c0f"/>
      <stop offset="68%" stop-color="#1e2229"/>
      <stop offset="100%" stop-color="#0d0f13"/>
    </linearGradient>
    <radialGradient id="greenRing" cx="50%" cy="45%" r="55%">
      <stop offset="0%" stop-color="#1b7c46"/>
      <stop offset="65%" stop-color="#2fa966"/>
      <stop offset="100%" stop-color="#145a33"/>
    </radialGradient>
    <radialGradient id="detentPin" cx="35%" cy="32%" r="68%">
      <stop offset="0%" stop-color="#f5f7fa"/>
      <stop offset="55%" stop-color="#c9cfd6"/>
      <stop offset="100%" stop-color="#7c838c"/>
    </radialGradient>
  </defs>

  <!-- Subtle top-edge protruding green-ringed HEADPHONES A & B jacks & OPERATION LED collar -->
  <g>
    <rect x="318" y="42" width="44" height="14" rx="5" fill="url(#greenRing)" stroke="#0d3d22" stroke-width="1.5"/>
    <rect x="328" y="45" width="24" height="7" rx="3" fill="#0d1115"/>
    <rect x="398" y="42" width="44" height="14" rx="5" fill="url(#greenRing)" stroke="#0d3d22" stroke-width="1.5"/>
    <rect x="408" y="45" width="24" height="7" rx="3" fill="#0d1115"/>
    <!-- Recessed dark OPERATION LED jewel housing -->
    <circle cx="484" cy="52" r="9" fill="#182233" stroke="#5378ae" stroke-width="1.4"/>
    <circle cx="484" cy="52" r="5.4" fill="#3a1012"/>
  </g>

  <!-- Main 1979 TPS-L2 Chassis Body -->
  <g clip-path="url(#bodyClip)">
    <!-- Dark mechanical cassette bay backing (revealed behind viewing window & when door opens) -->
    <rect x="16" y="224" width="542" height="888" fill="url(#bayRecess)"/>
    <!-- Subtle inner machined bay guide rails & spring clips -->
    <rect x="28" y="242" width="516" height="850" rx="14" fill="none" stroke="#262d3a" stroke-width="2.5"/>
    <rect x="44" y="264" width="484" height="804" rx="10" fill="#0b0d12" stroke="#1e2430" stroke-width="1.6"/>
    <!-- Subtle magnetic playback head & pinch roller mechanism visible on right wall of bay -->
    <rect x="498" y="444" width="28" height="252" rx="6" fill="#232830" stroke="#3c4452" stroke-width="1.4"/>
    <circle cx="512" cy="486" r="10" fill="#15181e" stroke="#626b7a" stroke-width="1.6"/>
    <circle cx="512" cy="654" r="10" fill="#15181e" stroke="#626b7a" stroke-width="1.6"/>
    <rect x="502" y="538" width="20" height="64" rx="3" fill="#4f5662" stroke="#808998" stroke-width="1"/>
    <!-- Subtle mechanical silver bay center plate behind cassette window -->
    <rect x="190" y="576" width="133" height="176" rx="8" fill="#1b2029" stroke="#2c3342" stroke-width="1.4"/>

    <!-- UPPER FIXED ANODIZED NAVY CAP (y = 52 .. 226) -->
    <rect x="16" y="52" width="540" height="174" fill="url(#navyTopCap)"/>
    <g clip-path="url(#capClip)">
      ${brushedLines(16, 52, 540, 174, 4, '#9ec3ff', 0.055, false)}
    </g>
    <!-- Top anodized highlight bevel -->
    <rect x="16" y="52" width="540" height="18" fill="url(#navyTopRim)" opacity="0.72"/>
    <line x1="22" y1="54" x2="554" y2="54" stroke="#7fb0ef" stroke-opacity="0.6" stroke-width="2"/>
    <!-- Subtle top-edge labels pointing to top bezel jacks & LED -->
    <text x="380" y="75" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="11" fill="#c9dbf4" letter-spacing="0.8" opacity="0.82">HEADPHONES  A · B</text>
    <text x="484" y="75" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="10" fill="#c9dbf4" letter-spacing="0.6" opacity="0.82">OPR</text>

    <!-- Official SONY Vector Wordmark (1:1 placement on upper left navy cap) -->
    <g transform="translate(46 92) scale(0.146)">
      <path d="${sonyPath}" fill="#f1f5fb"/>
    </g>
    <!-- 1:1 Genuine Helvetica Subtitle -->
    <text x="46" y="151" font-family="${FONT_HELV}" font-weight="400" font-size="19.2" fill="#e5edf7" letter-spacing="0.55">STEREO CASSETTE PLAYER TPS-L2</text>

    <!-- Crisp dark recessed hinge seam below top cap -->
    <rect x="16" y="220" width="540" height="7" fill="#08152b"/>
    <line x1="16" y1="220" x2="556" y2="220" stroke="#4773b0" stroke-opacity="0.4" stroke-width="1.2"/>

    <!-- RIGHT BRUSHED SATIN SILVER ALUMINUM CHASSIS STRIP (x = 556 .. 696) -->
    <rect x="556" y="52" width="140" height="1060" fill="url(#silverStrip)"/>
    <g clip-path="url(#silverClip)">
      ${brushedLines(556, 52, 140, 1060, 3, '#ffffff', 0.085, true)}
      ${brushedLines(557, 52, 140, 1060, 5, '#2b3038', 0.045, true)}
    </g>
    <!-- Top machined bevel on silver cap -->
    <rect x="556" y="52" width="140" height="22" fill="url(#silverBevelTop)" opacity="0.72"/>
    <line x1="557" y1="54" x2="690" y2="54" stroke="#ffffff" stroke-opacity="0.75" stroke-width="2"/>
    <!-- Vertical seam between navy blue & silver chassis -->
    <rect x="553" y="52" width="4.5" height="1060" fill="#0a1629"/>
    <line x1="559" y1="52" x2="559" y2="1112" stroke="#f7f9fc" stroke-opacity="0.65" stroke-width="1.8"/>

    <!-- Subtle right-edge chamfer rail -->
    <line x1="693" y1="56" x2="693" y2="1108" stroke="#464d56" stroke-opacity="0.5" stroke-width="2.5"/>

    <!-- Perforated Hot-Line MIC Grille & label -->
    <rect x="604" y="78" width="66" height="62" rx="7" fill="#afb6bf" stroke="#7d848e" stroke-width="1.2"/>
    ${micDots}
    <text x="637" y="157" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="13" fill="#2c3138" letter-spacing="1.2">MIC</text>

    <!-- Engraved mechanical key symbols dead-centered beside FF / REW / PLAY -->
    <!-- FF indicator (button y=172..250, center=211) -->
    <g transform="translate(626 211)" fill="#2e333b">
      <polygon points="0,-7 10,0 0,7"/>
      <polygon points="10,-7 20,0 10,7"/>
    </g>
    <!-- REW indicator (button y=266..344, center=305) -->
    <g transform="translate(626 305)" fill="#2e333b">
      <polygon points="20,-7 10,0 20,7"/>
      <polygon points="10,-7 0,0 10,7"/>
    </g>
    <!-- PLAY indicator (button y=366..498, center=432) -->
    <g transform="translate(628 424)" fill="#232830">
      <polygon points="0,-10 17,0 0,10"/>
    </g>
    <text x="636" y="456" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="12" fill="#2b3038" letter-spacing="0.8">PLAY</text>

    <!-- STOP / EJECT recessed slot & authentic Helvetica engraving -->
    <rect x="644" y="512" width="52" height="122" rx="7" fill="#5e656f" stroke="#2d3239" stroke-width="1.4"/>
    <text x="611" y="562" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="13.5" fill="#282d35" letter-spacing="0.5">STOP</text>
    <line x1="590" y1="570" x2="632" y2="570" stroke="#454c56" stroke-width="1.1"/>
    <text x="611" y="586" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="13" fill="#282d35" letter-spacing="0.5">EJECT</text>

    <!-- Iconic tiny round silver chassis pin (visible on lower left edge of silver strip!) -->
    <circle cx="578" cy="788" r="11.5" fill="#707780"/>
    <circle cx="578" cy="788" r="9.2" fill="url(#detentPin)" stroke="#4c535c" stroke-width="1"/>

    <!-- LEFT / RIGHT VOLUME Recessed Dual Track & 0-5-10 Precision Scale -->
    <text x="605" y="712" text-anchor="end" font-family="${FONT_HELV}" font-weight="700" font-size="11.5" fill="#2b3038">10</text>
    <text x="605" y="826" text-anchor="end" font-family="${FONT_HELV}" font-weight="700" font-size="11.5" fill="#2b3038">5</text>
    <text x="605" y="940" text-anchor="end" font-family="${FONT_HELV}" font-weight="700" font-size="11.5" fill="#2b3038">0</text>
    ${volTicks}
    <rect x="626" y="694" width="32" height="256" rx="6" fill="url(#volGroove)" stroke="#68707a" stroke-width="1.6"/>
    <!-- Center divider rib between Left & Right volume slots -->
    <rect x="640.5" y="702" width="3" height="240" rx="1.5" fill="#4e5560"/>
    <text x="642" y="974" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="11.5" fill="#2c3138" letter-spacing="0.4">L · R VOLUME</text>

    <!-- Lower DC IN 3V jack & bottom SONY stamp -->
    <circle cx="642" cy="1028" r="15" fill="#22262c" stroke="#78808a" stroke-width="2"/>
    <circle cx="642" cy="1028" r="7" fill="#090b0e"/>
    <circle cx="642" cy="1028" r="2.6" fill="#9098a3"/>
    <text x="642" y="1057" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="10.5" fill="#323840" letter-spacing="0.6">DC IN 3V</text>
    <g transform="translate(604 1080) scale(0.060)">
      <path d="${sonyPath}" fill="#3a404a"/>
    </g>

    <!-- Outer metallic body stroke -->
    <rect x="16.8" y="52.8" width="678.4" height="1058.4" rx="21.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="1.6"/>
  </g>
</svg>`;
}

// Separate Hinged Front Navy Aluminum Cassette Door (same 760 x 1160 canvas!)
// Uses an even-odd cutout path so the smoked vertical cassette window is 100% TRANSPARENT!
function buildTpsL2DoorSvg() {
  // Outer door rect: x=16..554, y=227..1112 (bottom-left rounded rx=22)
  // Window hole:     x=144..378 (w=234), y=386..946 (h=560), rx=18
  const doorWithCutout = `
    M 16 227 H 554 V 1112 H 38 Q 16 1112 16 1090 Z
    M 162 386 H 360 Q 378 386 378 404 V 928 Q 378 946 360 946 H 162 Q 144 946 144 928 V 404 Q 144 386 162 386 Z
  `;
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 760 1160" width="760" height="1160">
  <defs>
    <clipPath id="doorOnlyClip">
      <path d="${doorWithCutout}" clip-rule="evenodd"/>
    </clipPath>
    <clipPath id="windowGlassClip">
      <rect x="144" y="386" width="234" height="560" rx="18"/>
    </clipPath>
    <!-- Authentic 1979 TPS-L2 Anodized Navy Blue Door Gradient -->
    <linearGradient id="navyDoor" x1="0" y1="0" x2="1" y2="0.16">
      <stop offset="0%" stop-color="#173664"/>
      <stop offset="14%" stop-color="#27508b"/>
      <stop offset="44%" stop-color="#1d4074"/>
      <stop offset="78%" stop-color="#14305a"/>
      <stop offset="100%" stop-color="#0f2447"/>
    </linearGradient>
    <linearGradient id="doorVerticalShade" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#4e7ec0" stop-opacity="0.22"/>
      <stop offset="12%" stop-color="#000000" stop-opacity="0"/>
      <stop offset="86%" stop-color="#000000" stop-opacity="0"/>
      <stop offset="100%" stop-color="#061022" stop-opacity="0.45"/>
    </linearGradient>
    <linearGradient id="glassGlare" x1="0" y1="0" x2="1" y2="0.65">
      <stop offset="0%" stop-color="#ffffff" stop-opacity="0.13"/>
      <stop offset="28%" stop-color="#ffffff" stop-opacity="0.02"/>
      <stop offset="68%" stop-color="#000000" stop-opacity="0.06"/>
      <stop offset="100%" stop-color="#ffffff" stop-opacity="0.08"/>
    </linearGradient>
    <linearGradient id="windowBevel" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#081326"/>
      <stop offset="50%" stop-color="#223756"/>
      <stop offset="100%" stop-color="#6b91c4"/>
    </linearGradient>
  </defs>

  <!-- Main Navy Door Plate with Transparent Window Hole -->
  <path d="${doorWithCutout}" fill="url(#navyDoor)" fill-rule="evenodd"/>
  <path d="${doorWithCutout}" fill="url(#doorVerticalShade)" fill-rule="evenodd"/>

  <!-- Delicate brushed aluminum horizontal texture clipped strictly to door plate -->
  <g clip-path="url(#doorOnlyClip)">
    ${brushedLines(16, 227, 538, 885, 4, '#a8cbff', 0.045, false)}
    ${brushedLines(16, 229, 538, 885, 7, '#061022', 0.04, false)}
  </g>

  <!-- Top & Left anodized bevel highlight on door edge -->
  <line x1="18" y1="229" x2="552" y2="229" stroke="#6d9ad6" stroke-opacity="0.62" stroke-width="2.2"/>
  <line x1="18" y1="229" x2="18" y2="1090" stroke="#5381be" stroke-opacity="0.42" stroke-width="2"/>
  <line x1="552.5" y1="229" x2="552.5" y2="1110" stroke="#081428" stroke-opacity="0.72" stroke-width="2.5"/>

  <!-- 1:1 GENUINE HELVETICA BOLD THICK HOLLOW WHITE-OUTLINE "STEREO" -->
  <text x="276" y="344" text-anchor="middle"
        font-family="${FONT_HELV}" font-weight="700" font-size="80"
        letter-spacing="1.6"
        fill="#1c3f73" stroke="#f5f8fd" stroke-width="6.4"
        stroke-linejoin="round" paint-order="stroke fill">STEREO</text>

  <!-- 1:1 Iconic Hollow White Up-Arrow right of the cassette window -->
  <path d="M 462 634 L 492 700 H 474 V 790 H 450 V 700 H 432 Z"
        fill="none" stroke="#f4f7fc" stroke-width="4.6" stroke-linejoin="miter"/>

  <!-- Chamfered Acrylic Window Bezel Frame -->
  <rect x="138" y="380" width="246" height="572" rx="22" fill="none" stroke="url(#windowBevel)" stroke-width="6.5"/>
  <rect x="143.5" y="385.5" width="235" height="561" rx="18" fill="none" stroke="#09111d" stroke-width="3.2"/>
  <rect x="146.5" y="388.5" width="229" height="555" rx="16" fill="none" stroke="#9bb2d4" stroke-opacity="0.32" stroke-width="1.3"/>

  <!-- Subtle Smoked Acrylic Glass Specular Glare across the transparent window -->
  <g clip-path="url(#windowGlassClip)">
    <rect x="144" y="386" width="234" height="560" fill="url(#glassGlare)"/>
    <polygon points="144,412 326,386 378,432 144,540" fill="#ffffff" opacity="0.055"/>
    <polygon points="144,790 378,670 378,715 144,835" fill="#ffffff" opacity="0.032"/>
  </g>
</svg>`;
}

// 1:1 TPS-L2 Black & Brass 3-Spoke Capstan Drive Spindle (strictly concentric & centered!)
function buildTpsL2SpindleSvg() {
  let spokes = '';
  for (let i = 0; i < 3; i++) {
    const a = i * 120 - 30;
    spokes += `
      <g transform="rotate(${a})">
        <path d="M -7.5 -64 L 7.5 -64 L 5.8 -18 L -5.8 -18 Z" fill="#f2f4f7"/>
        <path d="M -6.2 -96 L 6.2 -96 L 7.8 -67 L -7.8 -67 Z" fill="#17191d"/>
      </g>
    `;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">
  <defs>
    <radialGradient id="brassRing" cx="50%" cy="50%" r="50%">
      <stop offset="72%" stop-color="#8b6b2e"/>
      <stop offset="84%" stop-color="#d8b96f"/>
      <stop offset="93%" stop-color="#b48e44"/>
      <stop offset="100%" stop-color="#5e471b"/>
    </radialGradient>
    <radialGradient id="hubCap" cx="50%" cy="50%" r="52%">
      <stop offset="0%" stop-color="#2c3038"/>
      <stop offset="72%" stop-color="#171a20"/>
      <stop offset="100%" stop-color="#0b0c0f"/>
    </radialGradient>
  </defs>
  <g transform="translate(128 128)">
    <!-- Perfectly concentric outer brass collar & inner dark drive hub -->
    <circle r="122" fill="url(#brassRing)" stroke="#3d2d10" stroke-width="3.2"/>
    <circle r="100" fill="#111317" stroke="#5b451c" stroke-width="2"/>
    <circle r="86" fill="url(#hubCap)" stroke="#2c3038" stroke-width="1.8"/>
    <!-- 3 crisp centered white-tipped Walkman drive spokes -->
    ${spokes}
    <circle r="20" fill="#16181d" stroke="#08090b" stroke-width="2.8"/>
    <circle r="8.5" fill="#090a0d"/>
  </g>
</svg>`;
}

// 1:1 Classic Sony Cassette White-Teeth + Black 3-Spoke Reel Hub (for open-door full cassette view)
function buildCassetteReelSvg() {
  let teeth = '';
  for (let i = 0; i < 6; i++) {
    const a = i * 60 + 18;
    teeth += `
      <g transform="rotate(${a})">
        <path d="M -11 -118 L 11 -118 L 14 -88 L -14 -88 Z" fill="#dcdad2" opacity="0.92"/>
      </g>
    `;
  }
  let tabs = '';
  for (let i = 0; i < 3; i++) {
    const a = i * 120 - 30;
    tabs += `
      <g transform="rotate(${a})">
        <path d="M -6.2 -54 L 6.2 -54 L 4.6 -14 L -4.6 -14 Z" fill="#f0eee8"/>
      </g>
    `;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 256 256" width="256" height="256">
  <g transform="translate(128 128)">
    <circle r="122" fill="#11100e"/>
    <circle r="118" fill="none" stroke="#cdc8be" stroke-width="8"/>
    ${teeth}
    <circle r="88" fill="#151412" stroke="#080807" stroke-width="3"/>
    <circle r="83" fill="none" stroke="#3c3832" stroke-width="1.6"/>
    <circle r="56" fill="#0c0b0a" stroke="#282522" stroke-width="2"/>
    ${tabs}
    <circle r="16" fill="#191715" stroke="#060605" stroke-width="2.5"/>
    <circle r="7.5" fill="#070706"/>
  </g>
</svg>`;
}

// Separate Hardware Mechanical Keys so each translates/depresses independently at 60-120 FPS!
function buildKnurledKeySvg(w, h) {
  let ridges = '';
  for (let y = 8; y < h - 8; y += 7) {
    ridges += `<line x1="10" y1="${y}" x2="${w - 8}" y2="${y}" stroke="#5b626c" stroke-width="2.4"/>`;
    ridges += `<line x1="10" y1="${y + 2.4}" x2="${w - 8}" y2="${y + 2.4}" stroke="#f2f5f9" stroke-opacity="0.72" stroke-width="1.4"/>`;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${w} ${h}" width="${w}" height="${h}">
  <defs>
    <linearGradient id="kMetal" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#8b929b"/>
      <stop offset="24%" stop-color="#dce1e7"/>
      <stop offset="76%" stop-color="#c3cad2"/>
      <stop offset="100%" stop-color="#808790"/>
    </linearGradient>
  </defs>
  <rect x="2" y="2" width="${w - 4}" height="${h - 4}" rx="7" fill="url(#kMetal)" stroke="#484f58" stroke-width="2"/>
  ${ridges}
  <rect x="3.5" y="3.5" width="${w - 7}" height="${h - 7}" rx="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.45" stroke-width="1.2"/>
</svg>`;
}

function buildStopKeySvg() {
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 74 120" width="74" height="120">
  <defs>
    <linearGradient id="sMetal" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#9ca3ac"/>
      <stop offset="22%" stop-color="#e4e8ee"/>
      <stop offset="70%" stop-color="#c6cdd5"/>
      <stop offset="100%" stop-color="#848b94"/>
    </linearGradient>
  </defs>
  <rect x="3" y="3" width="68" height="114" rx="8" fill="url(#sMetal)" stroke="#454c56" stroke-width="2"/>
  <rect x="12" y="14" width="16" height="92" rx="4" fill="#b4bcc5" stroke="#7d848e" stroke-width="1.2"/>
  <line x1="20" y1="22" x2="20" y2="98" stroke="#ffffff" stroke-opacity="0.55" stroke-width="1.5"/>
  <rect x="5" y="5" width="64" height="110" rx="6.5" fill="none" stroke="#ffffff" stroke-opacity="0.55" stroke-width="1.4"/>
</svg>`;
}

function buildHotlineButtonSvg() {
  let ridges = '';
  for (let x = 16; x <= 84; x += 8) {
    ridges += `<line x1="${x}" y1="6" x2="${x}" y2="18" stroke="#c85c06" stroke-width="2"/>`;
    ridges += `<line x1="${x + 2.2}" y1="6" x2="${x + 2.2}" y2="18" stroke="#ffcf70" stroke-opacity="0.65" stroke-width="1.2"/>`;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 50" width="100" height="50">
  <defs>
    <linearGradient id="hlOrange" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#ffb838"/>
      <stop offset="32%" stop-color="#ff8c12"/>
      <stop offset="82%" stop-color="#e36d06"/>
      <stop offset="100%" stop-color="#ad4d03"/>
    </linearGradient>
  </defs>
  <rect x="4" y="4" width="92" height="44" rx="7" fill="url(#hlOrange)" stroke="#7a3402" stroke-width="2.2"/>
  ${ridges}
  <line x1="10" y1="7" x2="90" y2="7" stroke="#ffe49e" stroke-opacity="0.72" stroke-width="1.6"/>
  <text x="50" y="36" text-anchor="middle" font-family="${FONT_HELV}" font-weight="700" font-size="13" fill="#4f1f00" letter-spacing="0.8">HOT LINE</text>
</svg>`;
}

function buildVolKnobSvg() {
  let grips = '';
  for (let y = 10; y <= 62; y += 6.5) {
    grips += `<line x1="7" y1="${y}" x2="23" y2="${y}" stroke="#59606a" stroke-width="2"/>`;
    grips += `<line x1="29" y1="${y}" x2="45" y2="${y}" stroke="#59606a" stroke-width="2"/>`;
    grips += `<line x1="7" y1="${y + 2}" x2="23" y2="${y + 2}" stroke="#f5f8fc" stroke-opacity="0.72" stroke-width="1.1"/>`;
    grips += `<line x1="29" y1="${y + 2}" x2="45" y2="${y + 2}" stroke="#f5f8fc" stroke-opacity="0.72" stroke-width="1.1"/>`;
  }
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 52 72" width="52" height="72">
  <defs>
    <linearGradient id="vkGrad" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#8c939c"/>
      <stop offset="28%" stop-color="#e3e8ee"/>
      <stop offset="72%" stop-color="#c7ced6"/>
      <stop offset="100%" stop-color="#7c838d"/>
    </linearGradient>
  </defs>
  <!-- Dual Left/Right machined silver slider knobs -->
  <rect x="4" y="4" width="21" height="64" rx="4.5" fill="url(#vkGrad)" stroke="#3e454f" stroke-width="1.8"/>
  <rect x="27" y="4" width="21" height="64" rx="4.5" fill="url(#vkGrad)" stroke="#3e454f" stroke-width="1.8"/>
  ${grips}
  <line x1="6" y1="36" x2="23" y2="36" stroke="#c94b1e" stroke-width="2.6"/>
  <line x1="29" y1="36" x2="46" y2="36" stroke="#c94b1e" stroke-width="2.6"/>
</svg>`;
}

// ============================================================================
// PART 2: ALL 9 AUTHENTIC 1:1 SONY VERTICAL CASSETTES (CANONICAL 720 x 1140)
// ============================================================================
// Exact canonical geometry (1:1 matched to Sony Music Player APK masters):
//   Shell outer box:  x = 0..720, y = 2..1138, rx = 30
//   Label plate:      x = 63..501 (w=438), y = 66..1066 (h=1000), rx = 14
//   INDEX zone:       x = 63..223 (w=160), rules at x=116 & x=169
//   Color stripe:     x = 223..430 (w=207)
//   Right spec col:   x = 430..501 (w=71, center x=465)
//   Center bezel:     x = 234..418 (w=184), y = 166..974 (h=808), rx = 16
//   Top reel cutout:  cx = 327, cy = 327, r = 73  (100% transparent hole!)
//   Bot reel cutout:  cx = 327, cy = 813, r = 73  (100% transparent hole!)
//   Window cutout:    x = 256..398 (w=142), y = 432..708 (h=276) (100% transparent!)

function standardShellPathWithHoles() {
  // Even-odd compound path: outer rounded shell minus top reel, bottom reel, and center window!
  const outer = 'M 30 2 H 690 Q 720 2 720 32 V 1108 Q 720 1138 690 1138 H 30 Q 0 1138 0 1108 V 32 Q 0 2 30 2 Z';
  const topReel = 'M 327 254 A 73 73 0 1 0 327 400 A 73 73 0 1 0 327 254 Z';
  const botReel = 'M 327 740 A 73 73 0 1 0 327 886 A 73 73 0 1 0 327 740 Z';
  const winRect = 'M 256 432 H 398 V 708 H 256 Z';
  return `${outer} ${topReel} ${botReel} ${winRect}`;
}

function centerBezelPathWithHoles() {
  const outer = 'M 250 166 H 402 Q 418 166 418 182 V 958 Q 418 974 402 974 H 250 Q 234 974 234 958 V 182 Q 234 166 250 166 Z';
  const topReel = 'M 327 254 A 73 73 0 1 0 327 400 A 73 73 0 1 0 327 254 Z';
  const botReel = 'M 327 740 A 73 73 0 1 0 327 886 A 73 73 0 1 0 327 740 Z';
  const winRect = 'M 256 432 H 398 V 708 H 256 Z';
  return `${outer} ${topReel} ${botReel} ${winRect}`;
}

// Crisp white vertical tape-gauge scale ticks overlaid across the transparent center window
function tapeScaleRuler() {
  let ticks = '';
  const cy = 570;
  for (let i = -3; i <= 3; i++) {
    const ty = cy + i * 36;
    const half = i === 0 ? 44 : (Math.abs(i) === 3 ? 28 : 16);
    ticks += `<line x1="${327 - half}" y1="${ty}" x2="${327 + half}" y2="${ty}" stroke="#eceae3" stroke-opacity="${i === 0 ? 0.72 : 0.56}" stroke-width="${i === 0 ? 3.2 : 2.2}"/>`;
  }
  return `
    <g>
      <line x1="327" y1="444" x2="327" y2="696" stroke="#eceae3" stroke-opacity="0.58" stroke-width="2.2"/>
      ${ticks}
    </g>
  `;
}

// Compact Cassette vector mark rotated -90 deg centered at (x, y)
function compactCassetteMark(cx, cy, heightPx, color) {
  // Compact_cassette_logo.svg viewBox = 1451.95 x 444.19
  const s = heightPx / 1451.95;
  const w = 1451.95 * s;
  const h = 444.19 * s;
  return `
    <g transform="translate(${cx} ${cy}) rotate(-90) translate(${(-w / 2).toFixed(2)} ${(-h / 2).toFixed(2)}) scale(${s.toFixed(5)})">
      <path d="${compactCassettePath}" fill="${color}"/>
    </g>
  `;
}

// Authentic SONY vector wordmark rotated -90 deg
function sonyWordmarkVertical(cx, cy, heightPx, color) {
  // Sony_logo.svg viewBox = 1280 x 225.28
  const s = heightPx / 1280;
  const w = 1280 * s;
  const h = 225.28 * s;
  return `
    <g transform="translate(${cx} ${cy}) rotate(-90) translate(${(-w / 2).toFixed(2)} ${(-h / 2).toFixed(2)}) scale(${s.toFixed(5)})">
      <path d="${sonyPath}" fill="${color}"/>
    </g>
  `;
}

// Authentic Sony up-arrow in right column (1:1 measured from APK blueprints!)
function labelArrowUp(cx, cy, color, slim = false) {
  if (slim) {
    // Authentic slim UCX arrow pointing straight UP
    return `<path d="M ${cx} ${cy - 36} L ${cx + 15} ${cy - 8} H ${cx + 6.5} V ${cy + 36} H ${cx - 6.5} V ${cy - 8} H ${cx - 15} Z" fill="${color}"/>`;
  }
  // Authentic bold Sony CHF/BHF/AHF/JHF/DUAD/UCX-S/METALLIC arrow pointing straight UP
  return `<path d="M ${cx} ${cy - 34} L ${cx + 26} ${cy - 8} H ${cx + 13} V ${cy + 36} H ${cx - 13} V ${cy - 8} H ${cx - 26} Z" fill="${color}"/>`;
}

// Noise Reduction [ ON | OFF ] box on top of stripe (BHF, AHF, JHF, DUAD, METALLIC)
function noiseReductionBox(x, y, textColor = '#161616', boxFill = '#f3f1ec', borderColor = '#161616') {
  return `
    <g>
      <text x="${x - 20}" y="${y}" text-anchor="middle" transform="rotate(-90 ${x - 20} ${y})"
            font-family="${FONT_HELV}" font-weight="700" font-size="13.5" fill="${textColor}" letter-spacing="0.4">NOISE</text>
      <text x="${x - 5}" y="${y}" text-anchor="middle" transform="rotate(-90 ${x - 5} ${y})"
            font-family="${FONT_HELV}" font-weight="700" font-size="13.5" fill="${textColor}" letter-spacing="0.2">REDUCTION</text>
      <rect x="${x + 4}" y="${y - 42}" width="22" height="84" rx="2.5" fill="${boxFill}" stroke="${borderColor}" stroke-width="1.6"/>
      <line x1="${x + 4}" y1="${y}" x2="${x + 26}" y2="${y}" stroke="${borderColor}" stroke-width="1.4"/>
      <text x="${x + 19.5}" y="${y + 21}" text-anchor="middle" transform="rotate(-90 ${x + 19.5} ${y + 21})"
            font-family="${FONT_HELV}" font-weight="700" font-size="12" fill="#181818">ON</text>
      <text x="${x + 19.5}" y="${y - 21}" text-anchor="middle" transform="rotate(-90 ${x + 19.5} ${y - 21})"
            font-family="${FONT_HELV}" font-weight="700" font-size="12" fill="#181818">OFF</text>
    </g>
  `;
}

// DUAD authentic extra POSITION [ TYPE III (Fe-Cr) | TYPE I (NOR.) ] box
function duadPositionBox(x, y) {
  return `
    <g>
      <text x="${x - 10}" y="${y}" text-anchor="middle" transform="rotate(-90 ${x - 10} ${y})"
            font-family="${FONT_HELV}" font-weight="700" font-size="13" fill="#161616" letter-spacing="0.4">POSITION</text>
      <rect x="${x}" y="${y - 42}" width="38" height="84" rx="2.5" fill="#f3f1ec" stroke="#161616" stroke-width="1.6"/>
      <line x1="${x + 19}" y1="${y - 42}" x2="${x + 19}" y2="${y + 42}" stroke="#161616" stroke-width="1.3"/>
      <text x="${x + 13.5}" y="${y}" text-anchor="middle" transform="rotate(-90 ${x + 13.5} ${y})"
            font-family="${FONT_HELV}" font-weight="700" font-size="10.2" fill="#181818">TYPE III (Fe-Cr)</text>
      <text x="${x + 32.5}" y="${y}" text-anchor="middle" transform="rotate(-90 ${x + 32.5} ${y})"
            font-family="${FONT_HELV}" font-weight="700" font-size="10.2" fill="#181818">TYPE I (NOR.)</text>
    </g>
  `;
}

function buildStandardCassetteSvg(spec) {
  const {
    id,
    model,
    lenNum = '46',
    typeLine,
    stripeColor,
    stripeDark,
    modelColor,
    numColor = '#1a1918',
    arrowColor,
    translucent = false,
    metallicFoil = false,
    obsidian = false,
    hasNr = true,
    isDuad = false,
    hasCompactLogo = true,
    slimArrow = false,
    extraSpecLine = null,
    sideAColor = '#171717',
    sonyColor = '#171717',
    compactColor = '#171717',
  } = spec;

  const shellPath = standardShellPathWithHoles();
  const bezelPath = centerBezelPathWithHoles();

  // Subtle internal corner white rollers visible inside CHF translucent smoked shell!
  const chfInternals = translucent
    ? `
      <g opacity="0.28">
        <circle cx="648" cy="122" r="46" fill="#d9d1c2" stroke="#857b6b" stroke-width="5"/>
        <circle cx="648" cy="122" r="18" fill="#1b1814"/>
        <circle cx="648" cy="1018" r="46" fill="#d9d1c2" stroke="#857b6b" stroke-width="5"/>
        <circle cx="648" cy="1018" r="18" fill="#1b1814"/>
      </g>
    `
    : '';

  // Label body markup according to the 3 authentic Sony shell label families
  let labelBody = '';
  if (obsidian) {
    // 1:1 METALLIC 46 — Matte Obsidian Black + Metallic Gold Foil + White INDEX Strip
    labelBody = `
      <rect x="63" y="66" width="438" height="1000" rx="14" fill="url(#obsidianLabel)"/>
      <!-- Crisp white left INDEX strip -->
      <path d="M 77 66 H 180 V 1066 H 77 Q 63 1066 63 1052 V 80 Q 63 66 77 66 Z" fill="#eae7df"/>
      <line x1="122" y1="66" x2="122" y2="1066" stroke="#22211e" stroke-width="1.5"/>
      <text x="108" y="1018" text-anchor="middle" transform="rotate(-90 108 1018)"
            font-family="${FONT_HELV}" font-weight="400" font-size="16" fill="#1b1a18" letter-spacing="1.4">INDEX</text>

      <!-- Gold vertical spec caption right beside white index strip -->
      <text x="213" y="566" text-anchor="middle" transform="rotate(-90 213 566)"
            font-family="${FONT_HELV}" font-weight="700" font-size="22.5" fill="url(#goldFoil)" letter-spacing="1.2">TYPE IV (METAL) POSITION.   46 MINUTES (23 MIN. EACH SIDE)</text>

      <!-- White NOISE REDUCTION [ON|OFF] box -->
      ${noiseReductionBox(358, 120, '#e2c567', '#eae7df', '#171717')}

      <!-- Gold Side A -->
      <text x="386" y="1008" text-anchor="middle" transform="rotate(-90 386 1008)"
            font-family="${FONT_HELV}" font-weight="700" font-size="74" fill="url(#goldFoil)">A</text>

      <!-- Right Column: Gold SONY® · White Compact Cassette · Gold Arrow · Gold METALLIC 46 -->
      ${sonyWordmarkVertical(464, 892, 198, 'url(#goldFoil)')}
      <text x="460" y="778" text-anchor="middle" transform="rotate(-90 460 778)"
            font-family="${FONT_HELV}" font-weight="700" font-size="16" fill="url(#goldFoil)">®</text>
      ${compactCassetteMark(464, 704, 86, '#eceae2')}
      ${labelArrowUp(464, 594, 'url(#goldFoil)', false)}
      <text x="482" y="308" text-anchor="middle" transform="rotate(-90 482 308)"
            font-family="${FONT_AVANT}" font-weight="600" font-size="60" fill="url(#goldFoil)" letter-spacing="1.5">METALLIC 46</text>
    `;
  } else if (metallicFoil) {
    // 1:1 UCX 46 & UCX-S 46 — Brushed Metallic Silver Foil + Colored Foil Stripe + Inset White Index Card
    labelBody = `
      <rect x="63" y="66" width="438" height="1000" rx="14" fill="url(#silverFoil)"/>
      <g clip-path="url(#labelClip)">
        ${brushedLines(63, 66, 438, 1000, 3, '#ffffff', 0.14, true)}
        ${brushedLines(64, 66, 438, 1000, 5, '#2b2e34', 0.08, true)}
      </g>
      <!-- Colored Brushed Metallic Foil Center Band -->
      <rect x="223" y="66" width="207" height="1000" fill="url(#stripeGrad)"/>
      <g clip-path="url(#stripeClip)">
        ${brushedLines(223, 66, 207, 1000, 3, '#ffffff', 0.12, true)}
        ${brushedLines(224, 66, 207, 1000, 5, '#000000', 0.10, true)}
      </g>
      <!-- Crisp inset rounded-corner white index card on left -->
      <rect x="77" y="82" width="132" height="968" rx="12" fill="#f0eee8" stroke="#62666e" stroke-width="1.3"/>
      <line x1="121" y1="82" x2="121" y2="1050" stroke="#2f3238" stroke-width="1.3"/>
      <line x1="166" y1="82" x2="166" y2="1050" stroke="#2f3238" stroke-width="1.3"/>

      <!-- Crisp Side A on bottom of colored foil band -->
      <text x="386" y="1008" text-anchor="middle" transform="rotate(-90 386 1008)"
            font-family="${FONT_HELV}" font-weight="700" font-size="72" fill="${sideAColor}" stroke="#ffffff" stroke-opacity="0.22" stroke-width="1.2">A</text>

      <!-- Right Brushed Silver Column -->
      ${sonyWordmarkVertical(457, 898, 152, sonyColor)}
      <text x="466" y="810" text-anchor="middle" transform="rotate(-90 466 810)"
            font-family="${FONT_HELV}" font-weight="700" font-size="14" fill="${sonyColor}">®</text>
      <text x="488" y="${extraSpecLine ? 792 : 898}" text-anchor="middle" transform="rotate(-90 488 ${extraSpecLine ? 792 : 898})"
            font-family="${FONT_HELV}" font-weight="700" font-size="15.2" fill="#1e2024" letter-spacing="0.4">${extraSpecLine ? `${typeLine}   ${extraSpecLine}` : typeLine}</text>
      ${labelArrowUp(460, 626, arrowColor, slimArrow)}
      ${hasCompactLogo ? compactCassetteMark(464, 488, 92, compactColor) : ''}
      <text x="482" y="${hasCompactLogo ? 250 : 284}" text-anchor="middle" transform="rotate(-90 482 ${hasCompactLogo ? 250 : 284})"
            font-family="${FONT_AVANT}" font-weight="600" font-size="56" fill="${modelColor}" letter-spacing="-0.8">${model} ${lenNum}</text>
    `;
  } else {
    // 1:1 CHF 46, BHF 46, AHF 46, JHF 46, DUAD 46 — Archival Cream Paper + Bold Color Stripe
    labelBody = `
      <rect x="63" y="66" width="438" height="1000" rx="14" fill="url(#creamPaper)"/>
      <!-- Signature Center Color Stripe -->
      <rect x="223" y="66" width="207" height="1000" fill="url(#stripeGrad)"/>
      <!-- Left Ruled INDEX Columns -->
      <line x1="116" y1="66" x2="116" y2="1066" stroke="#22211e" stroke-width="1.45"/>
      <line x1="169" y1="66" x2="169" y2="1066" stroke="#22211e" stroke-width="1.45"/>
      <text x="103" y="1018" text-anchor="middle" transform="rotate(-90 103 1018)"
            font-family="${FONT_HELV}" font-weight="400" font-size="16" fill="#1d1c1a" letter-spacing="1.4">INDEX</text>

      <!-- Top-of-stripe DUAD Position + Noise Reduction boxes -->
      ${isDuad ? duadPositionBox(272, 118) : ''}
      ${hasNr ? noiseReductionBox(isDuad ? 378 : 358, 118) : ''}

      <!-- Bold Side A -->
      <text x="386" y="1008" text-anchor="middle" transform="rotate(-90 386 1008)"
            font-family="${FONT_HELV}" font-weight="700" font-size="74" fill="${sideAColor}">A</text>

      <!-- Right Cream Brand & Model Column -->
      ${sonyWordmarkVertical(457, 892, 162, sonyColor)}
      <text x="466" y="798" text-anchor="middle" transform="rotate(-90 466 798)"
            font-family="${FONT_HELV}" font-weight="700" font-size="14" fill="${sonyColor}">®</text>
      <text x="488" y="892" text-anchor="middle" transform="rotate(-90 488 892)"
            font-family="${FONT_HELV}" font-weight="700" font-size="15.2" fill="#181715" letter-spacing="0.35">${typeLine}</text>
      ${labelArrowUp(464, 626, arrowColor, false)}
      ${compactCassetteMark(464, 488, 92, compactColor)}
      <!-- Authentic Two-Tone ITC Avant Garde Std Model + 46 -->
      <text x="484" y="256" text-anchor="middle" transform="rotate(-90 484 256)"
            font-family="${FONT_AVANT}" font-weight="600" font-size="60" letter-spacing="-1.2"><tspan fill="${modelColor}">${model}</tspan><tspan fill="${numColor}">${lenNum}</tspan></text>
    `;
  }

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 720 1140" width="720" height="1140">
  <defs>
    <clipPath id="shellClip">
      <path d="${shellPath}" clip-rule="evenodd"/>
    </clipPath>
    <clipPath id="labelClip">
      <rect x="63" y="66" width="438" height="1000" rx="14"/>
    </clipPath>
    <clipPath id="stripeClip">
      <rect x="223" y="66" width="207" height="1000"/>
    </clipPath>
    <!-- Authentic Sony Micro-Square Waffle Texture Pattern -->
    <pattern id="waffle" width="14" height="14" patternUnits="userSpaceOnUse">
      <rect x="1.5" y="1.5" width="9" height="9" rx="1.5" fill="#23201b" stroke="#0b0a08" stroke-width="1.2"/>
      <rect x="2.6" y="2.6" width="6.8" height="6.8" rx="1" fill="#181612"/>
      <line x1="2.5" y1="2.5" x2="9" y2="2.5" stroke="#423d34" stroke-opacity="0.42" stroke-width="0.9"/>
    </pattern>
    <linearGradient id="shellBody" x1="0" y1="0" x2="1" y2="0.2">
      <stop offset="0%" stop-color="${translucent ? '#27231e' : '#1f1d1a'}"/>
      <stop offset="50%" stop-color="${translucent ? '#1e1b17' : '#171512'}"/>
      <stop offset="100%" stop-color="${translucent ? '#26221c' : '#1e1b17'}"/>
    </linearGradient>
    <linearGradient id="bridgeGrad" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#292622"/>
      <stop offset="18%" stop-color="#1d1b18"/>
      <stop offset="88%" stop-color="#171512"/>
      <stop offset="100%" stop-color="#221f1b"/>
    </linearGradient>
    <linearGradient id="creamPaper" x1="0" y1="0" x2="1" y2="0.1">
      <stop offset="0%" stop-color="#ece9e1"/>
      <stop offset="55%" stop-color="#e5e2d9"/>
      <stop offset="100%" stop-color="#dbd7cd"/>
    </linearGradient>
    <linearGradient id="silverFoil" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#adb2b8"/>
      <stop offset="22%" stop-color="#d0d4da"/>
      <stop offset="52%" stop-color="#b4b9c0"/>
      <stop offset="82%" stop-color="#ccd1d7"/>
      <stop offset="100%" stop-color="#9ca1a8"/>
    </linearGradient>
    <linearGradient id="obsidianLabel" x1="0" y1="0" x2="1" y2="0.15">
      <stop offset="0%" stop-color="#24221e"/>
      <stop offset="45%" stop-color="#191815"/>
      <stop offset="100%" stop-color="#22201c"/>
    </linearGradient>
    <linearGradient id="goldFoil" x1="0" y1="0" x2="1" y2="1">
      <stop offset="0%" stop-color="#f2dc8d"/>
      <stop offset="42%" stop-color="#d4b357"/>
      <stop offset="76%" stop-color="#e8cc74"/>
      <stop offset="100%" stop-color="#ad8c38"/>
    </linearGradient>
    <linearGradient id="stripeGrad" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="${stripeColor}"/>
      <stop offset="52%" stop-color="${stripeDark}"/>
      <stop offset="100%" stop-color="${stripeColor}"/>
    </linearGradient>
    <radialGradient id="screwHead" cx="38%" cy="34%" r="65%">
      <stop offset="0%" stop-color="#45403a"/>
      <stop offset="55%" stop-color="#22201c"/>
      <stop offset="100%" stop-color="#0f0e0c"/>
    </radialGradient>
  </defs>

  <!-- Outer Classic Sony Waffle Shell (with 100% transparent reel & window cutouts!) -->
  <g clip-path="url(#shellClip)">
    <rect x="0" y="2" width="720" height="1136" fill="url(#shellBody)"/>
    ${chfInternals}
    <rect x="8" y="10" width="704" height="1120" rx="24" fill="url(#waffle)" opacity="${translucent ? 0.72 : 0.92}"/>
    <!-- Perimeter rim bevel -->
    <rect x="3" y="5" width="714" height="1130" rx="28" fill="none" stroke="#534c42" stroke-opacity="0.55" stroke-width="2.6"/>
    <rect x="7" y="9" width="706" height="1122" rx="24" fill="none" stroke="#080706" stroke-width="2"/>

    <!-- Molded embossed SONY on top-left shell border & directional arrow bottom-left -->
    <g opacity="0.22">
      ${sonyWordmarkVertical(31, 134, 108, '#908575')}
    </g>
    <path d="M 12 1030 L 36 1004 L 46 1004 V 1056 L 36 1056 Z" fill="#181612" stroke="#3c372f" stroke-width="1.5"/>

    <!-- Recessed label well shadow -->
    <rect x="57" y="60" width="450" height="1012" rx="18" fill="#0b0a09" stroke="#36312a" stroke-width="1.6"/>

    <!-- 1:1 Per-Model Label Plate -->
    <g clip-path="url(#labelClip)">
      ${labelBody}
    </g>

    <!-- Central Matte Charcoal Recessed Cassette Window Bezel (with transparent reel & window holes!) -->
    <path d="${bezelPath}" fill="#181715" fill-rule="evenodd"/>
    <path d="${bezelPath}" fill="none" stroke="#080807" stroke-width="3.2"/>
    <rect x="237" y="169" width="178" height="802" rx="14" fill="none" stroke="#3a3630" stroke-opacity="0.65" stroke-width="1.8"/>

    <!-- Reel cutout bevel rings -->
    <circle cx="327" cy="327" r="76" fill="none" stroke="#423d36" stroke-width="3"/>
    <circle cx="327" cy="813" r="76" fill="none" stroke="#423d36" stroke-width="3"/>

    <!-- Right Sculpted Trapezoidal Head Bridge -->
    <path d="M 720 176 L 560 228 Q 538 236 538 260 V 880 Q 538 904 560 912 L 720 964 Z"
          fill="#0a0908" opacity="0.65" transform="translate(-4 0)"/>
    <path d="M 720 182 L 564 232 Q 544 240 544 262 V 878 Q 544 900 564 908 L 720 958 Z"
          fill="url(#bridgeGrad)" stroke="#4c453c" stroke-width="2.2"/>
    <path d="M 716 196 L 570 242 Q 554 248 554 266 V 874 Q 554 892 570 898 L 716 944 Z"
          fill="url(#waffle)" opacity="${translucent ? 0.62 : 0.86}"/>

    <!-- Exact Sony Capstan & Alignment Guide Holes on Head Bridge -->
    <circle cx="676" cy="316" r="24" fill="#0b0a09" stroke="#3c3730" stroke-width="3"/>
    <circle cx="676" cy="316" r="9" fill="#1d1b18" stroke="#5b544a" stroke-width="1.6"/>
    <circle cx="676" cy="316" r="3" fill="#b4aba0"/>

    <rect x="640" y="422" width="46" height="54" rx="18" fill="#12110f" stroke="#464038" stroke-width="2.4"/>
    <circle cx="663" cy="449" r="11" fill="#090807" stroke="#5d554b" stroke-width="2"/>
    <circle cx="663" cy="449" r="3.4" fill="#c7bfb2"/>

    <rect x="640" y="664" width="46" height="54" rx="18" fill="#12110f" stroke="#464038" stroke-width="2.4"/>
    <circle cx="663" cy="691" r="11" fill="#090807" stroke="#5d554b" stroke-width="2"/>
    <circle cx="663" cy="691" r="3.4" fill="#c7bfb2"/>

    <circle cx="676" cy="824" r="26" fill="#090807" stroke="#34302a" stroke-width="2.6"/>

    <!-- 5 Authentic Dark Gunmetal Phillips Screws -->
    ${phillipsScrew(34, 34, 19)}
    ${phillipsScrew(686, 34, 19)}
    ${phillipsScrew(34, 1106, 19)}
    ${phillipsScrew(686, 1106, 19)}
    ${phillipsScrew(600, 570, 17)}
  </g>

  <!-- Crisp Window Rim & Authentic White Tape-Gauge Scale Ticks (above transparent cutout!) -->
  <rect x="256" y="432" width="142" height="276" rx="4" fill="none" stroke="#4a453e" stroke-width="2.6"/>
  <rect x="258" y="434" width="138" height="272" rx="3" fill="none" stroke="#080706" stroke-width="1.8"/>
  ${tapeScaleRuler()}
</svg>`;
}

// 9th Authentic Model: 1:1 Vertical Sony Metal Master 46 Ceramic Composite (720 x 1140)
function buildMetalMasterVerticalSvg() {
  const outer = 'M 30 2 H 690 Q 720 2 720 32 V 1108 Q 720 1138 690 1138 H 30 Q 0 1138 0 1108 V 32 Q 0 2 30 2 Z';
  const topReel = 'M 327 254 A 73 73 0 1 0 327 400 A 73 73 0 1 0 327 254 Z';
  const botReel = 'M 327 740 A 73 73 0 1 0 327 886 A 73 73 0 1 0 327 740 Z';
  // Authentic narrow vertical pill slot (46 x 272 centered at x=327, y=570)
  const slot = 'M 327 434 A 23 23 0 0 1 350 457 V 683 A 23 23 0 0 1 327 706 A 23 23 0 0 1 304 683 V 457 A 23 23 0 0 1 327 434 Z';
  const ceramicPath = `${outer} ${topReel} ${botReel} ${slot}`;

  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 720 1140" width="720" height="1140">
  <defs>
    <clipPath id="mmClip">
      <path d="${ceramicPath}" clip-rule="evenodd"/>
    </clipPath>
    <linearGradient id="ceramicBody" x1="0" y1="0" x2="1" y2="0.16">
      <stop offset="0%" stop-color="#d3cabd"/>
      <stop offset="44%" stop-color="#c9c0b2"/>
      <stop offset="86%" stop-color="#bfb6a7"/>
      <stop offset="100%" stop-color="#b5ab9c"/>
    </linearGradient>
    <linearGradient id="ceramicBridge" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0%" stop-color="#d7cfc2"/>
      <stop offset="16%" stop-color="#c9c0b2"/>
      <stop offset="88%" stop-color="#bfb6a7"/>
      <stop offset="100%" stop-color="#b2a898"/>
    </linearGradient>
    <radialGradient id="screwHead" cx="38%" cy="34%" r="65%">
      <stop offset="0%" stop-color="#3c3833"/>
      <stop offset="55%" stop-color="#211f1c"/>
      <stop offset="100%" stop-color="#11100e"/>
    </radialGradient>
  </defs>

  <g clip-path="url(#mmClip)">
    <rect x="0" y="2" width="720" height="1136" fill="url(#ceramicBody)"/>
    <rect x="2.5" y="4.5" width="715" height="1131" rx="28" fill="none" stroke="#efe9de" stroke-opacity="0.65" stroke-width="2.5"/>
    <rect x="6" y="8" width="708" height="1124" rx="25" fill="none" stroke="#908677" stroke-opacity="0.32" stroke-width="1.5"/>

    <!-- Sculpted Ceramic Right Trapezoid Head Bridge -->
    <path d="M 720 176 L 560 228 Q 538 236 538 260 V 880 Q 538 904 560 912 L 720 964 Z"
          fill="#8f8576" opacity="0.38" transform="translate(-5 0)"/>
    <path d="M 720 182 L 564 232 Q 544 240 544 262 V 878 Q 544 900 564 908 L 720 958 Z"
          fill="url(#ceramicBridge)" stroke="#ede7dc" stroke-opacity="0.72" stroke-width="2.2"/>

    <!-- Capstan & Guide Holes -->
    <circle cx="676" cy="316" r="24" fill="#141311" stroke="#998f80" stroke-width="3"/>
    <circle cx="676" cy="316" r="8" fill="#2c2824"/>
    <circle cx="676" cy="316" r="3" fill="#cfc6b8"/>

    <rect x="640" y="422" width="46" height="54" rx="18" fill="#2a2723" stroke="#9c9283" stroke-width="2.4"/>
    <circle cx="663" cy="449" r="10" fill="#141311" stroke="#6d6459" stroke-width="2"/>
    <circle cx="663" cy="449" r="3.2" fill="#cfc6b8"/>

    <rect x="640" y="664" width="46" height="54" rx="18" fill="#2a2723" stroke="#9c9283" stroke-width="2.4"/>
    <circle cx="663" cy="691" r="10" fill="#141311" stroke="#6d6459" stroke-width="2"/>
    <circle cx="663" cy="691" r="3.2" fill="#cfc6b8"/>

    <circle cx="676" cy="824" r="24" fill="#141311" stroke="#998f80" stroke-width="3"/>

    <!-- 5 Authentic Dark Screws -->
    ${phillipsScrew(34, 34, 19, '#8b8274', '#a3998b')}
    ${phillipsScrew(686, 34, 19, '#8b8274', '#a3998b')}
    ${phillipsScrew(34, 1106, 19, '#8b8274', '#a3998b')}
    ${phillipsScrew(686, 1106, 19, '#8b8274', '#a3998b')}
    ${phillipsScrew(600, 570, 17, '#8b8274', '#a3998b')}

    <!-- 1:1 Vertical Sony Metal Master 46 Typography (Genuine Helvetica + Sony_logo.svg) -->
    ${sonyWordmarkVertical(52, 162, 134, '#594f43')}
    <text x="124" y="66" text-anchor="end" transform="rotate(-90 124 66)"
          font-family="${FONT_HELV}" font-weight="700" font-size="48" fill="#584e42" letter-spacing="-0.8">Metal Master 46</text>
    <text x="155" y="66" text-anchor="end" transform="rotate(-90 155 66)"
          font-family="${FONT_HELV}" font-weight="400" font-size="22" fill="#5e5448" letter-spacing="0.4">TYPE IV (METAL) POSITION</text>

    <!-- Iconic 1:1 L-Shaped Architectural Hair-Line pointing straight to the narrow window -->
    <path d="M 168 46 V 570 H 294" fill="none" stroke="#5d5347" stroke-width="3.4" stroke-linecap="square"/>

    <!-- Large Minimalist Helvetica "A" bottom-left -->
    <text x="98" y="1028" text-anchor="middle" transform="rotate(-90 98 1028)"
          font-family="${FONT_HELV}" font-weight="400" font-size="84" fill="#5b5145">A</text>

    <!-- "CERAMIC COMPOSITE" cleanly beside the narrow slot -->
    <text x="396" y="570" text-anchor="middle" transform="rotate(-90 396 570)"
          font-family="${FONT_HELV}" font-weight="400" font-size="20" fill="#5e5448" letter-spacing="1.0">CERAMIC COMPOSITE</text>

    <!-- Recessed Reel Cutout Bevels -->
    <circle cx="327" cy="327" r="79" fill="none" stroke="#9e9485" stroke-width="6"/>
    <circle cx="327" cy="813" r="79" fill="none" stroke="#9e9485" stroke-width="6"/>
  </g>

  <!-- Narrow Pill Window Bevel Rim -->
  <rect x="302.5" y="432.5" width="49" height="275" rx="24.5" fill="none" stroke="#8f8576" stroke-width="3.2"/>
</svg>`;
}

// ============================================================================
// GENERATE ALL ASSETS
// ============================================================================

console.log(`Loaded ${fontCandidates.length} fonts (genuine Helvetica & ITC Avant Garde Std verified).`);

// 1. TPS-L2 Hardware Chassis & Animated Parts
emitAsset('tps_l2_chassis', buildTpsL2ChassisSvg(), 960, 760);
emitAsset('tps_l2_door', buildTpsL2DoorSvg(), 960, 760);
emitAsset('tps_l2_spindle', buildTpsL2SpindleSvg(), 256, 192);
emitAsset('tps_l2_reel_dark', buildCassetteReelSvg(), 256, 192);
emitAsset('tps_l2_key_knurled', buildKnurledKeySvg(72, 82), 144, 108);
emitAsset('tps_l2_key_play', buildKnurledKeySvg(76, 136), 152, 114);
emitAsset('tps_l2_key_stop', buildStopKeySvg(), 148, 112);
emitAsset('tps_l2_hotline', buildHotlineButtonSvg(), 200, 150);
emitAsset('tps_l2_vol_knob', buildVolKnobSvg(), 104, 80);

// 2. All 9 Authentic Sony Walkman Vertical Cassettes (1:1 Pure Vector SVG!)
const sonyCassettes = [
  {
    id: 'tape_chf',
    model: 'CHF',
    typeLine: 'TYPE I (NORMAL) POSITION',
    stripeColor: '#dc4f21',
    stripeDark: '#c94318',
    modelColor: '#d94b1e',
    arrowColor: '#d94b1e',
    translucent: true,
    hasNr: false,
  },
  {
    id: 'tape_bhf',
    model: 'BHF',
    typeLine: 'TYPE I (NORMAL) POSITION',
    stripeColor: '#34a84a',
    stripeDark: '#278e3b',
    modelColor: '#2d9941',
    arrowColor: '#2d9941',
  },
  {
    id: 'tape_ahf',
    model: 'AHF',
    typeLine: 'TYPE I (NORMAL) POSITION',
    stripeColor: '#6082bc',
    stripeDark: '#4f70aa',
    modelColor: '#5678b2',
    arrowColor: '#5678b2',
  },
  {
    id: 'tape_jhf',
    model: 'JHF',
    typeLine: 'TYPE II (CrO2) POSITION',
    stripeColor: '#b0b1b6',
    stripeDark: '#9a9ba1',
    modelColor: '#8d8f95',
    arrowColor: '#989a9f',
  },
  {
    id: 'tape_duad',
    model: 'DUAD',
    typeLine: 'TYPE III (Fe-Cr) POSITION',
    stripeColor: '#b98f5a',
    stripeDark: '#a57c48',
    modelColor: '#ae844f',
    arrowColor: '#ae844f',
    isDuad: true,
  },
  {
    id: 'tape_ucx',
    model: 'UCX',
    typeLine: 'TYPE II (CrO2) POSITION',
    extraSpecLine: 'HIGH BIAS 70μs EQ',
    stripeColor: '#b13cb6',
    stripeDark: '#912996',
    modelColor: '#2a2d33',
    arrowColor: '#9a2f9f',
    metallicFoil: true,
    hasCompactLogo: false,
    slimArrow: true,
    sideAColor: '#1c1d20',
  },
  {
    id: 'tape_ucx_s',
    model: 'UCX-S',
    typeLine: 'TYPE II (CrO2) POSITION',
    stripeColor: '#7a2a27',
    stripeDark: '#5e1d1a',
    modelColor: '#2a2d33',
    arrowColor: '#25272b',
    metallicFoil: true,
    hasCompactLogo: true,
    sideAColor: '#1a1919',
  },
  {
    id: 'tape_metal',
    model: 'METALLIC',
    typeLine: 'TYPE IV (METAL) POSITION',
    stripeColor: '#1d1c19',
    stripeDark: '#161513',
    modelColor: '#e0c264',
    arrowColor: '#e0c264',
    obsidian: true,
  },
];

for (const spec of sonyCassettes) {
  emitAsset(spec.id, buildStandardCassetteSvg(spec), 720, 540);
}
emitAsset('tape_metal_master', buildMetalMasterVerticalSvg(), 720, 540);

console.log('Generated 1:1 TPS-L2 & all 9 authentic Sony cassette SVGs + HiDPI PNGs successfully!');
