//! Lo que el líquido calcula en la CPU antes de dibujar: el cbuffer con los nodos y los enlaces, y
//! la caja que cubre.
//!
//! La rejilla de culling, que decide qué elementos recorre cada píxel, es su propia pieza: `rejilla`.

mod rejilla;

use super::color_rgba;
use super::puente::{CamaraGpu, Escena, LiquidoGpu, Nodo};

use rejilla::repartir;
pub use rejilla::{REJILLA_MAX_CELDAS, REJILLA_MAX_INDICES, REJILLA_MAX_LADO};

/// Lo que pase del tope no se dibuja en el líquido (cada píxel recorre todo: es para un menú).
pub const MAX_NODOS: usize = 256;

pub const MAX_ARISTAS: usize = 512;

/// Forma del líquido, en múltiplos del radio que se ve del nodo.
pub struct FormaLiquido {
    /// Radio de la gota del nodo.
    pub gota: f32,
    /// Radio del tubo de un enlace en lo más fino, en radios del enlace (`enlace`).
    pub cuello: f32,
    /// k de la smin: cuánto se funden, en radios que se ven de la gota de cada extremo. Como en
    /// nodos, donde el radio del nodo era a la vez el del enlace y la fusión daba un cuello tan
    /// grande como su gota. Si fuera en radios del enlace, el cuello quedaría pequeño junto a las
    /// gotas grandes de la colmena, que miden el doble que un nodo (Katana, 2026-11-24: «cuellos con
    /// la forma que tiene el shader nodos»). Con ella se funden también las gotas de una pieza.
    pub fusion: f32,
    pub opacidad: f32,
    /// El nodo resalta sobre su gota.
    pub oscurecer: f32,
    /// La de una gota, que ocupa su nodo entero: solo asoma alrededor. Como la del vórtice de nodos.
    pub gota_vortice: f32,
    /// El radio del enlace (mundo): el grosor de los tubos, el mismo para todos. En nodos, un enlace
    /// iba del vórtice (60) a un nodo (16) y su tubo tomaba el radio menor, el del nodo: 16. En la
    /// colmena los dos extremos son gotas, de tamaños distintos, y sus tubos son los de nodos.
    pub enlace: f32,
}

pub const FORMA: FormaLiquido = FormaLiquido {
    gota: 1.6,
    cuello: 0.22,
    fusion: 1.6,
    opacidad: 0.55,
    oscurecer: 0.25,
    gota_vortice: 1.15,
    enlace: 16.0,
};

/// Gotas que el líquido rodea con su anillo: la distancia de cada una ocupa su sitio en un buffer
/// de este tamaño (`PasadaLiquido`). Los nodos de más se pintan como un nodo de nodos.
pub const MAX_GOTAS: usize = 16;

/// radios de la gota: lo que asoma, alrededor de ella, el anillo que le pinta el líquido de los
/// enlaces. La gota choca con la vista a esa distancia, para que quepa.
pub const ANILLO: f32 = FORMA.gota_vortice - 1.0;

pub const ALCANCE_FUSION: f32 = 4.0;

fn menor(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

fn mayor(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
}

/// Un extremo de un puente: un racimo, o el punto medio de varios de una misma pieza.
#[derive(Clone, Debug, PartialEq)]
enum Extremo {
    Nodo(usize),
    Medio(Vec<usize>),
}

/// Los puentes que dibuja el líquido: uno por pareja de piezas enlazadas, aunque las unan varios
/// enlaces. Varios tubos entre dos piezas iban casi paralelos y se fundían a medias, con un agujero
/// entre ellos; un solo puente queda bien definido (Katana, 2026-11-24). En el lado de una pieza
/// con varios racimos enlazados, el puente sale del punto medio de ellos: se mueve seguido al
/// arrastrar, sin saltar de un racimo a otro. Los enlaces dentro de una pieza no se dibujan: sus
/// racimos ya son una burbuja. En el orden en que aparece cada pareja en `aristas`; `pieza`, la de
/// cada uno de los `nn` nodos.
fn puentes(aristas: &[u32], nn: usize, pieza: &[u32]) -> Vec<(Extremo, Extremo)> {
    // cada pareja: sus piezas y los racimos enlazados de cada lado, sin repetir
    let mut parejas: Vec<([u32; 2], [Vec<usize>; 2])> = Vec::new();
    for par in aristas.chunks_exact(2) {
        let (a, b) = (par[0] as usize, par[1] as usize);
        if a >= nn || b >= nn || pieza[a] == pieza[b] {
            continue;
        }
        let (pa, pb) = (pieza[a], pieza[b]);
        let sitio = match parejas.iter().position(|(p, _)| *p == [pa, pb] || *p == [pb, pa]) {
            Some(s) => s,
            None => {
                parejas.push(([pa, pb], [Vec::new(), Vec::new()]));
                parejas.len() - 1
            }
        };
        let (piezas, lados) = &mut parejas[sitio];
        for (x, px) in [(a, pa), (b, pb)] {
            let lado = &mut lados[usize::from(piezas[1] == px)];
            if !lado.contains(&x) {
                lado.push(x);
            }
        }
    }
    let extremo = |v: Vec<usize>| {
        if v.len() == 1 {
            Extremo::Nodo(v[0])
        } else {
            Extremo::Medio(v)
        }
    };
    parejas
        .into_iter()
        .map(|(_, [a, b])| (extremo(a), extremo(b)))
        .collect()
}

/// Rellena `liquido` y deja en `caja` la del líquido en mundo. Ver el puente.
pub fn rellenar_liquido(
    escena: &Escena,
    nodos: &[Nodo],
    aristas: &[u32],
    piezas: &[u32],
    liquido: &mut LiquidoGpu,
    caja: &mut [f32; 4],
    con_rejilla: bool,
) -> bool {
    let nn = (escena.cuenta_nodos as usize).min(MAX_NODOS).min(nodos.len());
    if nn == 0 {
        return false;
    }
    let n = &nodos[..nn];
    // el radio que se ve: el del mundo por el factor (los topes de zoom)
    let factor = if escena.factor_radio > 0.0 {
        escena.factor_radio
    } else {
        1.0
    };
    // todo finito, o sin líquido este fotograma: un NaN o un infinito (o una escala 0) darían
    // índices de celda basura y escrituras fuera de los arrays
    let escala_buena = escena.escala.is_finite() && escena.escala > 0.0;
    if !escala_buena || !factor.is_finite() {
        return false;
    }
    if n.iter()
        .any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.radio.is_finite())
    {
        return false;
    }
    *caja = [3.4e38, 3.4e38, -3.4e38, -3.4e38];
    // cada nodo es una gota, que ocupa su nodo entero (el remolino mide su radio): la gota del
    // líquido es más pequeña, para que solo asome alrededor, y es un anillo que la sigue. Como el
    // vórtice de nodos. Las que pasen de MAX_GOTAS, círculos, como un nodo de nodos
    let encoge = FORMA.gota_vortice / FORMA.gota;
    liquido.anillo = [ANILLO, FORMA.enlace * factor, 0.0, 0.0];
    for (i, p) in n.iter().enumerate() {
        let gota = i < MAX_GOTAS;
        let radio = p.radio * factor;
        let visible = radio * if gota { encoge } else { 1.0 };
        // su pieza: sin piezas, cada uno la suya
        let pieza = piezas.get(i).copied().unwrap_or(i as u32);
        liquido.nodos[i] = [p.x, p.y, visible, pieza as f32];
        let [r, g, b, _] = color_rgba(p.rgba);
        liquido.colores[i] = [r, g, b, if gota { radio } else { 0.0 }];
        let margen = visible * (FORMA.gota + FORMA.fusion) + 2.0 / escena.escala;
        caja[0] = menor(caja[0], p.x - margen);
        caja[1] = menor(caja[1], p.y - margen);
        caja[2] = mayor(caja[2], p.x + margen);
        caja[3] = mayor(caja[3], p.y + margen);
    }
    // los puentes: el punto medio de un lado va detrás de los nodos, como un ancla, con la pieza,
    // el color medio y la gota mayor de sus racimos (la del cuello). No es una gota: el líquido no
    // la pinta, solo funde su cuello con la burbuja de su pieza (colores.a < 0). Sin sitio, el
    // primero de sus racimos
    let pieza: Vec<u32> = (0..nn).map(|i| liquido.nodos[i][3] as u32).collect();
    let mut anclas = nn;
    let mut extremo = |e: Extremo, l: &mut LiquidoGpu| -> u32 {
        match e {
            Extremo::Nodo(i) => i as u32,
            Extremo::Medio(v) if anclas >= MAX_NODOS => v[0] as u32,
            Extremo::Medio(v) => {
                let cuantos = v.len() as f32;
                let mut ancla = [0.0, 0.0, 0.0, pieza[v[0]] as f32];
                let mut color = [0.0, 0.0, 0.0, -1.0];
                for &i in &v {
                    ancla[0] += l.nodos[i][0] / cuantos;
                    ancla[1] += l.nodos[i][1] / cuantos;
                    ancla[2] = mayor(ancla[2], l.nodos[i][2]);
                    for (c, d) in color.iter_mut().zip(&l.colores[i]).take(3) {
                        *c += d / cuantos;
                    }
                }
                l.nodos[anclas] = ancla;
                l.colores[anclas] = color;
                anclas += 1;
                (anclas - 1) as u32
            }
        }
    };
    let mut na = 0;
    for (a, b) in puentes(aristas, nn, &pieza) {
        if na >= MAX_ARISTAS {
            break;
        }
        let (a, b) = (extremo(a, liquido), extremo(b, liquido));
        liquido.aristas[na / 2][(na % 2) * 2] = a;
        liquido.aristas[na / 2][(na % 2) * 2 + 1] = b;
        na += 1;
    }
    liquido.forma = [FORMA.gota, FORMA.cuello, FORMA.fusion, FORMA.opacidad];
    liquido.cuenta[0] = FORMA.oscurecer;
    liquido.cuenta[1] = nn as f32;
    liquido.cuenta[2] = na as f32;
    // valores finitos pero extremos pueden desbordar la caja a infinito
    if !(caja[2] - caja[0]).is_finite() || !(caja[3] - caja[1]).is_finite() {
        return false;
    }
    repartir(liquido, nn as u32, na as u32, caja, 2.0 / escena.escala, con_rejilla);
    true
}

/// Ver el puente.
pub fn max_gotas() -> u32 {
    MAX_GOTAS as u32
}

/// Ver el puente.
pub fn rellenar_liquido_en_camara(
    escena: &Escena,
    nodos: &[Nodo],
    aristas: &[u32],
    piezas: &[u32],
    liquido: &mut LiquidoGpu,
    camara: &mut CamaraGpu,
    con_rejilla: bool,
) -> bool {
    rellenar_liquido(escena, nodos, aristas, piezas, liquido, &mut camara.caja, con_rejilla)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cerca(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn nodo(x: f32, y: f32, radio: f32, rgba: u32) -> Nodo {
        Nodo {
            x,
            y,
            radio,
            rgba,
            celdas: 0,
        }
    }

    fn escena(nodos: u32) -> Escena {
        Escena {
            centro_x: 10.0,
            centro_y: -5.0,
            escala: 2.0,
            cuenta_nodos: nodos,
            resaltado: 3,
            factor_radio: 1.0,
            ..Escena::default()
        }
    }

    #[test]
    fn cubre_los_nodos_y_salta_los_enlaces_rotos() {
        let nodos = [nodo(0.0, 0.0, 10.0, 0xff00_00ff), nodo(100.0, 0.0, 10.0, 0x00ff_00ff)];
        // el segundo par apunta a un nodo que no existe
        let pares = [0, 1, 0, 7];
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(rellenar_liquido(
            &escena(2),
            &nodos,
            &pares,
            &[],
            &mut l,
            &mut caja,
            true
        ));
        assert!(cerca(l.cuenta[1], 2.0) && cerca(l.cuenta[2], 1.0), "el roto, fuera");
        assert!(l.aristas[0][0] == 0 && l.aristas[0][1] == 1, "el enlace bueno");
        assert!(cerca(l.colores[0][0], 1.0) && cerca(l.colores[0][1], 0.0) && cerca(l.colores[1][1], 1.0));
        // margen = radio que se ve (10 por lo que encoge la gota, con factor 1) × (gota + fusión) +
        // 2 / escala
        let margen = 10.0 * FORMA.gota_vortice / FORMA.gota * (FORMA.gota + FORMA.fusion) + 1.0;
        assert!(cerca(caja[0], -margen) && cerca(caja[2], 100.0 + margen));
        assert!(cerca(caja[1], -margen) && cerca(caja[3], margen));
    }

    #[test]
    fn sin_nodos_no_hay_liquido_y_el_tope_se_respeta() {
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(!rellenar_liquido(&escena(0), &[], &[], &[], &mut l, &mut caja, true));
        let muchos = vec![nodo(1.0, 2.0, 3.0, 0xffff_ffff); 300];
        assert!(rellenar_liquido(
            &escena(300),
            &muchos,
            &[],
            &[],
            &mut l,
            &mut caja,
            true
        ));
        assert!(cerca(l.cuenta[1], MAX_NODOS as f32));
        // la cabecera dice 5 nodos pero solo llegaron 2: no se lee de más
        let pocos = vec![nodo(1.0, 2.0, 3.0, 0xffff_ffff); 2];
        assert!(rellenar_liquido(&escena(5), &pocos, &[], &[], &mut l, &mut caja, true));
        assert!(cerca(l.cuenta[1], 2.0));
    }

    /// Un NaN, un infinito, una escala 0 o una caja que se desborda: sin líquido.
    #[test]
    fn lo_que_no_es_finito_no_llega_a_la_rejilla() {
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        let mut con = |primero: Nodo, escala: f32| {
            let e = Escena { escala, ..escena(2) };
            let nodos = [primero, nodo(100.0, 0.0, 10.0, 0xffff_ffff)];
            rellenar_liquido(&e, &nodos, &[], &[], &mut l, &mut caja, true)
        };
        let blanco = 0xffff_ffff;
        assert!(!con(nodo(f32::NAN, 0.0, 10.0, blanco), 2.0), "x NaN");
        assert!(!con(nodo(0.0, f32::INFINITY, 10.0, blanco), 2.0), "y infinita");
        assert!(!con(nodo(0.0, 0.0, f32::NAN, blanco), 2.0), "radio NaN");
        assert!(!con(nodo(0.0, 0.0, 10.0, blanco), 0.0), "escala 0");
        assert!(!con(nodo(0.0, 0.0, 10.0, blanco), f32::NAN), "escala NaN");
        // finitos, pero la caja (con el margen de la gota) pasa de 3,4·10³⁸
        assert!(!con(nodo(-3e38, 0.0, 1e38, blanco), 2.0), "caja desbordada");
        assert!(con(nodo(0.0, 0.0, 10.0, blanco), 2.0), "finito, sí");
    }

    /// El factor de la cámara (los topes de zoom) agranda o encoge las gotas.
    #[test]
    fn el_factor_de_radio_escala_las_gotas() {
        let nodos = [nodo(0.0, 0.0, 10.0, 0xff00_00ff), nodo(100.0, 0.0, 40.0, 0x00ff_00ff)];
        let e = Escena {
            factor_radio: 0.5,
            ..escena(2)
        };
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        rellenar_liquido(&e, &nodos, &[], &[], &mut l, &mut caja, true);
        // cada gota ocupa su nodo: la del líquido encoge
        let encoge = FORMA.gota_vortice / FORMA.gota;
        assert!(cerca(l.nodos[0][2], 5.0 * encoge) && cerca(l.nodos[1][2], 20.0 * encoge));
        // el nodo grande marca el borde derecho: 20 encogido × (gota + fusión) + 2 / escala
        assert!(cerca(
            caja[2],
            100.0 + 20.0 * encoge * (FORMA.gota + FORMA.fusion) + 1.0
        ));
        // y su gota es el anillo, que sigue a la gota, con el radio de su rejilla
        assert!(cerca(l.colores[0][3], 5.0) && cerca(l.colores[1][3], 20.0));
        assert_eq!(
            l.anillo,
            [ANILLO, FORMA.enlace * 0.5, 0.0, 0.0],
            "el tubo, también con el factor"
        );
    }

    /// Los tubos, del grosor de los de nodos, todos iguales; y cada nodo, con su pieza: las gotas de
    /// una pieza se funden.
    #[test]
    fn los_tubos_son_los_de_nodos_y_cada_nodo_lleva_su_pieza() {
        let nodos = [
            nodo(0.0, 0.0, 60.0, 0xffff_ffff),
            nodo(300.0, 0.0, 20.0, 0xffff_ffff),
            nodo(600.0, 0.0, 20.0, 0xffff_ffff),
        ];
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        rellenar_liquido(&escena(3), &nodos, &[0, 1], &[0, 1, 1], &mut l, &mut caja, true);
        assert!(cerca(l.anillo[1], 16.0));
        assert_eq!([l.nodos[0][3], l.nodos[1][3], l.nodos[2][3]], [0.0, 1.0, 1.0]);
        // sin piezas, cada uno la suya
        rellenar_liquido(&escena(3), &nodos, &[0, 1], &[], &mut l, &mut caja, true);
        assert_eq!([l.nodos[0][3], l.nodos[1][3], l.nodos[2][3]], [0.0, 1.0, 2.0]);
    }

    /// Varios enlaces entre dos piezas son un solo puente, que sale del punto medio de los racimos
    /// enlazados de cada lado; los de dentro de una pieza no se dibujan; sin piezas, los enlaces de
    /// siempre.
    #[test]
    fn un_solo_puente_entre_dos_piezas() {
        // el 0 suelto, enlazado con el 1 y el 2, que son una pieza; el 1 y el 2, enlazados entre sí
        let p = puentes(&[0, 1, 0, 2, 1, 2], 3, &[0, 1, 1]);
        assert_eq!(p, vec![(Extremo::Nodo(0), Extremo::Medio(vec![1, 2]))]);
        // al revés, el mismo puente
        let p = puentes(&[1, 0, 2, 0], 3, &[0, 1, 1]);
        assert_eq!(p, vec![(Extremo::Medio(vec![1, 2]), Extremo::Nodo(0))]);
        // sin piezas, cada uno la suya: los enlaces de siempre, sin repetir
        let p = puentes(&[0, 1, 1, 2, 0, 1], 3, &[0, 1, 2]);
        assert_eq!(
            p,
            vec![
                (Extremo::Nodo(0), Extremo::Nodo(1)),
                (Extremo::Nodo(1), Extremo::Nodo(2))
            ]
        );
    }

    /// El punto medio va detrás de los nodos, como un ancla que no es una gota.
    #[test]
    fn el_ancla_del_puente_va_detras_de_los_nodos() {
        let nodos = [
            nodo(0.0, 0.0, 20.0, 0xff00_00ff),
            nodo(300.0, -50.0, 10.0, 0x00ff_00ff),
            nodo(300.0, 50.0, 30.0, 0x0000_ffff),
        ];
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(rellenar_liquido(
            &escena(3),
            &nodos,
            &[0, 1, 0, 2, 1, 2],
            &[0, 1, 1],
            &mut l,
            &mut caja,
            true
        ));
        assert!(
            cerca(l.cuenta[1], 3.0) && cerca(l.cuenta[2], 1.0),
            "tres nodos y un puente"
        );
        assert_eq!((l.aristas[0][0], l.aristas[0][1]), (0, 3));
        let encoge = FORMA.gota_vortice / FORMA.gota;
        let ancla = l.nodos[3];
        assert!(cerca(ancla[0], 300.0) && cerca(ancla[1], 0.0), "en medio");
        assert!(cerca(ancla[2], 30.0 * encoge), "con la gota mayor");
        assert!(cerca(ancla[3], 1.0), "de su pieza");
        assert!(l.colores[3][3] < 0.0, "no es una gota");
        assert!(
            cerca(l.colores[3][1], 0.5) && cerca(l.colores[3][2], 0.5),
            "el color medio"
        );
    }

    /// Pasadas MAX_GOTAS, círculos: no hay distancia de su gota que leer.
    #[test]
    fn las_que_pasan_del_tope_no_tienen_anillo() {
        let nodos = vec![nodo(0.0, 0.0, 10.0, 0xffff_ffff); MAX_GOTAS + 2];
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        rellenar_liquido(&escena(MAX_GOTAS as u32 + 2), &nodos, &[], &[], &mut l, &mut caja, true);
        assert!(l.colores[..MAX_GOTAS].iter().all(|c| c[3] > 0.0));
        assert!(l.colores[MAX_GOTAS..MAX_GOTAS + 2].iter().all(|c| c[3] == 0.0));
    }

    // ---- la cuenta del shader (pasada_liquido), copiada aquí; la gota, como un círculo ----

    #[derive(Clone, Copy)]
    struct Muestra {
        d: f32,
        col: [f32; 3],
    }

    fn smin_ref(a: f32, b: f32, k: f32) -> (f32, f32) {
        let h = (0.5 + 0.5 * (b - a) / k).clamp(0.0, 1.0);
        let m = (k - (a - b).abs()).max(0.0) / k;
        (a.min(b) - m * m * k * 0.25, h)
    }

    /// Lo que hay en la celda de (px, py).
    fn celda_de(l: &LiquidoGpu, px: f32, py: f32) -> usize {
        let cols = l.rejilla[3] as i32;
        let filas = l.cuenta[3] as i32;
        let cx = (((px - l.rejilla[0]) / l.rejilla[2]).floor() as i32).clamp(0, cols - 1);
        let cy = (((py - l.rejilla[1]) / l.rejilla[2]).floor() as i32).clamp(0, filas - 1);
        (cy * cols + cx) as usize
    }

    /// El campo en (px, py): con la lista de la celda (como el shader) o con la lista completa.
    fn evaluar(l: &LiquidoGpu, px: f32, py: f32, con_rejilla: bool) -> Muestra {
        let mut m = Muestra { d: 1e9, col: [0.0; 3] };
        let nn = l.cuenta[1] as u32;
        let na = l.cuenta[2] as u32;
        let plegar = |m: &mut Muestra, e: u32| {
            if e < nn {
                let n = l.nodos[e as usize];
                let r = n[2];
                let (d, h) = smin_ref((px - n[0]).hypot(py - n[1]) - l.forma[0] * r, m.d, l.forma[2] * r);
                m.d = d;
                for j in 0..3 {
                    m.col[j] += h * (l.colores[e as usize][j] - m.col[j]);
                }
                return;
            }
            let q = (e - nn) as usize;
            let (a, b) = (
                l.aristas[q / 2][(q % 2) * 2] as usize,
                l.aristas[q / 2][(q % 2) * 2 + 1] as usize,
            );
            let (na, nb) = (l.nodos[a], l.nodos[b]);
            let (abx, aby) = (nb[0] - na[0], nb[1] - na[1]);
            let largo2 = (abx * abx + aby * aby).max(1e-6);
            let t = (((px - na[0]) * abx + (py - na[1]) * aby) / largo2).clamp(0.0, 1.0);
            // el tubo, del grosor del enlace; y lo más que se funde, con la gota mayor de sus extremos
            let capsula = (px - na[0] - abx * t).hypot(py - na[1] - aby * t) - l.forma[1] * l.anillo[1];
            let (d, h) = smin_ref(capsula, m.d, l.forma[2] * na[2].max(nb[2]));
            m.d = d;
            for j in 0..3 {
                let c = l.colores[a][j] + t * (l.colores[b][j] - l.colores[a][j]);
                m.col[j] += h * (c - m.col[j]);
            }
        };
        if !con_rejilla {
            for e in 0..nn + na {
                plegar(&mut m, e);
            }
            return m;
        }
        let celda = celda_de(l, px, py);
        let w = l.celdas[celda / 4][celda % 4];
        for k in (w & 0xFFFF)..(w & 0xFFFF) + (w >> 16) {
            let k = k as usize;
            let doble = l.indices[k / 8][(k / 2) % 4];
            plegar(&mut m, if k % 2 == 1 { doble >> 16 } else { doble & 0xFFFF });
        }
        m
    }

    struct Config {
        semilla: u32,
        ancho: f32,
        alto: f32,
        escala: f32,
    }

    /// 256 nodos (el tope) al azar, en estrella con anillo.
    fn grafo(cfg: &Config) -> (Vec<Nodo>, Vec<u32>) {
        let mut semilla = cfg.semilla;
        let mut azar = || {
            semilla = semilla.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (semilla >> 8) as f32 / 16_777_216.0
        };
        let mut nodos = Vec::new();
        for i in 0..256_u32 {
            let (x, y) = (azar() * cfg.ancho, azar() * cfg.alto);
            nodos.push(nodo(
                x,
                y,
                22.0,
                0x89b4_faff_u32.wrapping_add(i.wrapping_mul(0x0100_0000)),
            ));
        }
        let mut pares = Vec::new();
        for i in 1..256 {
            pares.extend([0, i]);
        }
        for i in 1..255 {
            pares.extend([i, i + 1]);
        }
        (nodos, pares)
    }

    /// Peor diferencia (en 1/255) entre el RGBA8 con y sin rejilla, elementos por píxel y píxeles
    /// con líquido.
    fn comparar(cfg: &Config) -> (i32, f64, i32) {
        let (nodos, pares) = grafo(cfg);
        let e = Escena {
            escala: cfg.escala,
            ..escena(256)
        };
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(rellenar_liquido(&e, &nodos, &pares, &[], &mut l, &mut caja, true));
        let aa = 2.0 / e.escala;
        // lo que sale de verdad del shader, en RGBA8: cobertura con un píxel de suavizado y color
        // oscurecido, premultiplicados como en la textura
        let rgba8 = |m: &Muestra, canal: usize| {
            let alfa = l.forma[3] * (0.5 - m.d * e.escala).clamp(0.0, 1.0);
            let v = if canal == 3 {
                alfa
            } else {
                m.col[canal] * (1.0 - l.cuenta[0]) * alfa
            };
            (v.clamp(0.0, 1.0) * 255.0).round() as i32
        };
        let (mut peor, mut visibles, mut recorridos) = (0, 0, 0.0);
        for j in 0..160 {
            for i in 0..160 {
                let px = caja[0] + (caja[2] - caja[0]) * (i as f32 + 0.5) / 160.0;
                let py = caja[1] + (caja[3] - caja[1]) * (j as f32 + 0.5) / 160.0;
                let completa = evaluar(&l, px, py, false);
                let celda = evaluar(&l, px, py, true);
                for c in 0..4 {
                    peor = peor.max((rgba8(&completa, c) - rgba8(&celda, c)).abs());
                }
                if completa.d <= aa {
                    visibles += 1;
                }
                let c = celda_de(&l, px, py);
                recorridos += f64::from(l.celdas[c / 4][c % 4] >> 16);
            }
        }
        (peor, recorridos / (160.0 * 160.0), visibles)
    }

    #[test]
    fn la_rejilla_no_cambia_lo_que_se_ve() {
        let mut peor_total = 0;
        let mut por_pixel_max = 0.0_f64;
        for semilla in [12345, 777, 31337] {
            for (ancho, alto) in [(3000.0, 1500.0), (1200.0, 600.0)] {
                for escala in [0.8, 2.0] {
                    let (peor, por_pixel, visibles) = comparar(&Config {
                        semilla,
                        ancho,
                        alto,
                        escala,
                    });
                    assert!(visibles > 500, "hay líquido que comparar");
                    peor_total = peor_total.max(peor);
                    por_pixel_max = por_pixel_max.max(por_pixel);
                }
            }
        }
        assert!(peor_total <= 1, "igual con y sin rejilla (±1/255): {peor_total}");
        assert!(
            por_pixel_max < 300.0,
            "bastante menos que la lista completa: {por_pixel_max}"
        );
    }

    /// Si las listas no caben con 32 × 32 celdas, celdas más grandes: caben, y cada una con sus
    /// elementos en el orden de siempre.
    #[test]
    fn si_no_caben_las_listas_agranda_las_celdas() {
        // 256 nodos en dos esquinas opuestas, unidos en cruz: cada enlace cruza la caja entera
        let nodos: Vec<Nodo> = (0..256)
            .map(|i| {
                let esquina = if i % 2 == 1 { 5000.0 } else { 0.0 };
                nodo(esquina, esquina, 22.0, 0xffff_ffff)
            })
            .collect();
        // cada nodo con el siguiente y con el de tres más allá: 510 diagonales
        let mut pares = Vec::new();
        for i in 0..255 {
            pares.extend([i, i + 1, i, (i + 3) % 256]);
        }
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(rellenar_liquido(
            &escena(256),
            &nodos,
            &pares,
            &[],
            &mut l,
            &mut caja,
            true
        ));
        let (cols, filas) = (l.rejilla[3] as usize, l.cuenta[3] as usize);
        assert!(cols * filas < REJILLA_MAX_CELDAS, "con 32 × 32 no caben: más grandes");
        assert!(cols * filas > 1, "pero no una sola");
        let mut total = 0;
        for c in 0..cols * filas {
            let w = l.celdas[c / 4][c % 4];
            let (inicio, cuantos) = (w & 0xFFFF, w >> 16);
            total += cuantos;
            let mut antes = None;
            for k in inicio as usize..(inicio + cuantos) as usize {
                let doble = l.indices[k / 8][(k / 2) % 4];
                let e = if k % 2 == 1 { doble >> 16 } else { doble & 0xFFFF };
                assert!(antes < Some(e), "en el orden de siempre");
                antes = Some(e);
            }
        }
        assert!(total <= REJILLA_MAX_INDICES, "y caben");
    }

    /// Si caben, las celdas más pequeñas: 32 a lo largo de la caja.
    #[test]
    fn si_caben_las_celdas_son_las_mas_pequenas() {
        let nodos: Vec<Nodo> = (0..9).map(|i| nodo(i as f32 * 40.0, 0.0, 10.0, 0xffff_ffff)).collect();
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(rellenar_liquido(
            &escena(9),
            &nodos,
            &[0, 1, 1, 2],
            &[],
            &mut l,
            &mut caja,
            true
        ));
        assert_eq!(l.rejilla[3] as u32, REJILLA_MAX_LADO, "32 a lo ancho");
    }
}
