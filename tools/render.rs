//! Offline demo composer. Run via tools/demo.ps1 to rebuild the audio.
use std::{f32::consts::TAU, io::{Write, BufWriter}};
const RATE: usize = if cfg!(hires) {96000} else {44100};

struct Mix {
    lr: Vec<[f32; 2]>,
    beat: f32,
    seed: u32,
}

impl Mix {
    fn note(&mut self, start: f32, beats: f32, key: i32, level: f32, pan: f32, voice: u8) {
        let hz = 440.0 * 2f32.powf((key as f32 - 69.) / 12.);
        let offset = (start * self.beat * RATE as f32) as usize;
        let dur = beats * self.beat;
        for (i, lr) in self.lr.iter_mut().skip(offset).take((dur * RATE as f32) as usize).enumerate() {
            let t = i as f32 / RATE as f32;
            let p = t * TAU * hz;
            let v = match voice {
                0 => (p.sin() + 0.25*(2.*p).sin())*(-t*3.).exp(), // bass
                1 => ((p*1.002).sin() + (p*0.998).sin() + 0.24*(p*2.).sin())*
                    (1.-(-t*7.).exp()) * (-t*0.9).exp(), // pad
                2 => ((p + 1.1*(p*2.).sin()*(-6.*t).exp()).sin() + 0.19*(3.*p).sin()) * (-3.6*t).exp(),
                3 => ((52.*t - 2.5*(-t*32.).exp())*TAU).sin() * (-t*12.).exp(),
                _ => {
                    self.seed=self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    let noise = (self.seed as i32 as f32) / i32::MAX as f32;
                    if voice==4 { (noise*0.72+(p*0.99).sin()*0.33)*(-t*20.).exp() }
                    else { (noise+0.18*p.sin())*(-t*65.).exp() }
                }
            };
            let x = v * level * (t*350.).min(1.) * ((dur-t)*15.).min(1.);
            lr[0]+=x*(1.-pan);
            lr[1]+=x*(1.+pan);
        }
    }
}

fn main() {
    let n:usize = std::env::args().nth(1).unwrap().parse().unwrap();
    let beat=60./[96.,78.,84.,108.,124.,94.,68.,115.,76.,100.][n];
    let bars = [56,44,48,72,80,56,40,64,52,60][n];
    let seconds = ((bars*4) as f32*beat+3.) as usize;
    let mut mix=Mix{lr:vec![[0.;2];seconds*RATE],beat,seed:1405};
    let key = [50,48,45,53,46,52,43,48,47,50][n];
    // Four-note seventh and ninth voicings above scale-degree basses.
    let chords = [[0, 4,7,11,14],[2,5,9,12,16],[4,7,11,14,17],[5,9,12,16,19],
                  [7,11,14,17,21],[9,12,16,19,23],[2,6,9,12,16]];
    let changes=[[3,2,1,4,3,2,5,0],[5,3,0,4,5,1,2,3],[1,4,0,5,3,6,1,4],
                 [0,2,3,4,1,2,3,3],[5,5,3,2,5,4,3,4]][n%5];
    let motif=[[3,2,1,4,3,2,1,2],[1,3,2,3,4,2,3,1],[2,4,3,1,3,1,2,4]][n%3];
    for bar in 0..bars {
        let at=(bar*4) as f32;
        let part=bar/8;
        let chord = chords[changes[(bar+if part%3==2 {4} else {0})%8]];
        for (j, &note) in chord[1..].iter().enumerate() {
            mix.note(at+j as f32*0.026,5.,key+note,0.052,(j as f32-1.5)*0.32,1);
            mix.note(at+j as f32*0.044,3.,key+note,0.057,0.1,2);
        }
        for (j,&index) in motif.iter().enumerate() {
            let st=at+j as f32*0.5+if j%2==1 {0.027} else {0.};
            if (bar+j+n)%5!=0 && part%4!=3 {
                let pitch=key+chord[index]+if (part%3==1 || j<2) && n!=6 {12} else {0};
                mix.note(st,1.5,pitch,if j==0 {0.09} else {0.062},0.13,2);
                mix.note(st+0.75,1.45,pitch,0.025,-0.65,2);
                mix.note(st+1.5,1.5,pitch,0.012,0.66,2);
            }
            if bar<4 || bar>=bars-4 || (part%4==2 && bar%8<4) { continue; }
            if j==0 || j==3 || j==6 {
                mix.note(st,1.43,key+chord[0]-12+if j==6 {7} else {0},0.23,0.,0);
            }
            if n==6 || n==8 { continue; }
            if j==0 || j==4 || (bar%2==1 && j==7) || (n==4 && j%2==0) {
                mix.note(st,0.58,36,0.46,0.,3);
            }
            if j==2 || j==6 { mix.note(st,0.5,55,0.19,0.,4); }
            mix.note(st,0.2,108,if j%2==0 {0.04} else {0.083},-0.2,5);
        }
    }
    let mut out=BufWriter::new(std::fs::File::create(if cfg!(hires) {"target/master.pcm"} else {"target/mix.pcm"}).unwrap());
    for (i,lr) in mix.lr.iter().enumerate() {
        let t=i as f32 / RATE as f32;
        let fade=(t*12.).min(1.)*((seconds as f32-t)/6.).min(1.);
        for x in lr {
            let y=(x*1.8).tanh()*fade*0.94;
            if cfg!(hires) {
                out.write_all(&y.to_le_bytes()).unwrap();
            } else {
                out.write_all(&((y * 32767.) as i16).to_le_bytes()).unwrap();
            }
        }
    }
}
