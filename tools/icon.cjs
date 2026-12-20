// Native icon exports. Run with Node, FFmpeg and @resvg/resvg-js installed.
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { Resvg } = require(require.resolve('@resvg/resvg-js', {
  paths: [path.join(__dirname, '../.tools/icon'), __dirname]
}));
process.chdir(path.join(__dirname, '../native'));

const pathData = fs.readFileSync('../.reference/walkman-2000.svg','utf8').match(/d="(M 103\.9,[^"]+)"/)[1];
const wrap = (inner,size='1024 1024',attrs='width="1024" height="1024"') =>
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 '+size+'" '+attrs+'>'+inner+'</svg>';
const gold = '#ffce71';
const bg = '#111217';
const word = '<path d="'+pathData+'" fill="'+gold+'"/>';
const wordOutlined =
  '<path d="'+pathData+'" fill="'+bg+'" stroke="'+bg+'" stroke-width="6.8" stroke-linejoin="round" stroke-linecap="round"/>' +
  word;
const dots = [];
for(let row=-12;row<=12;row++){
 for(let col=-12;col<=12;col++){
   const x=col*38, y=row*38, radius=Math.hypot(x,y);
   const ring=0.5+0.5*Math.cos(radius*.044-0.58*Math.sin(Math.atan2(y,x)*4));
   const edge=Math.max(0,Math.min(1,(488-radius)/96));
   if(radius>492) continue;
   const k=(.26+ring*.74)*edge;
   dots.push('<circle cx="'+(512+x)+'" cy="'+(512+y)+'" r="'+(1.9+5.6*k).toFixed(2)+'" fill="#ffffff" opacity="'+(.10+.62*k).toFixed(2)+'"/>');
 }
}
const svg=wrap('<defs><path id="case" d="M230 0H794Q1024 0 1024 230V794Q1024 1024 794 1024H230Q0 1024 0 794V230Q0 0 230 0Z"/></defs><use href="#case" fill="'+bg+'"/>'+dots.join('')+'<g transform="translate(45 354) scale(6.75)">'+wordOutlined+'</g>');
const adaptiveFg=wrap('<g transform="translate(154 154) scale(0.70)">'+dots.join('')+'<g transform="translate(45 354) scale(6.75)">'+wordOutlined+'</g></g>');
const write = (file, data) => {
  fs.mkdirSync(path.dirname(file), { recursive: true });
  fs.writeFileSync(file, data);
};
const render = text => new Resvg(text).render().asPng();
const tile = render(svg);
write('assets/icon.png',tile);
write("assets/icon.svg",svg);
const mark=wrap('<g transform="translate(-16 0)">'+word+'</g>','104 50','width="624" height="300"');
write('assets/mark.svg',mark);
write('assets/mark.png',render(mark));
const sony=fs.readFileSync('../.reference/sony-wordmark.svg','utf8');
if(/<script|<image|foreignObject/i.test(sony)) throw Error('Expected only vector paths');
write('assets/sony.png',render(sony));
const resize = (png, width, fmt = 'rgba') => execFileSync('ffmpeg',[
  '-v','error','-i','pipe:0','-frames:v','1','-vf','scale='+width+':'+width+':flags=lanczos',
  '-pix_fmt',fmt,'-f','image2pipe','-vcodec','png','pipe:1'
], { input:png, maxBuffer: 16 * 1024 * 1024 });
const sizes = [16,20,24,32,40,48,64,96,128,256];
const index = Buffer.alloc(6 + 16 * sizes.length);
index.writeUInt16LE(1,2);
index.writeUInt16LE(sizes.length,4);
let pos = index.length;
const images = sizes.map((size,i) => {
  const png = resize(tile, size);
  const start = 6+16*i;
  index[start] = index[start+1] = size % 256;
  index.writeUInt16LE(1,start+4);
  index.writeUInt16LE(32,start+6);
  index.writeUInt32LE(png.length,start+8);
  index.writeUInt32LE(pos,start+12);
  pos += png.length;
  return png;
});
write('assets/icon.ico', Buffer.concat([index,...images]));
for (const [density, n] of [['mdpi',48],['hdpi',72],['xhdpi',96],['xxhdpi',144],['xxxhdpi',192]]) {
  write('res/mipmap-'+density+'/ic_launcher.png',resize(tile,n));
}
write('res/drawable-nodpi/ic_launcher_foreground.png', resize(render(adaptiveFg), 432));
// Apple applies its own corner mask. Give it a full, opaque square.
const square = svg.replace(/<path id="case" d="[^"]+"\/>/,'<rect id="case" x="-10" y="-10" width="1044" height="1044"/>');
const folder = 'ios/Images.xcassets';
write(folder+'/AppIcon.appiconset/Icon.png',resize(render(square),1024,'rgb24'));
const info = { version:1, author:'xcode' };
write(folder+'/Contents.json', JSON.stringify({info},null,2));
write(folder+'/AppIcon.appiconset/Contents.json',JSON.stringify({
  images:[{ filename:'Icon.png', idiom:'universal', platform:'ios', size:'1024x1024' }], info
},null,2));
