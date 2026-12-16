//! Lo que el líquido calcula en la CPU antes de dibujar: el cbuffer con los nodos y los enlaces, y
//! la caja que cubre.
//!
//! La rejilla de culling, que decide qué elementos recorre cada píxel, es su propia pieza: `rejilla`.

mod red;
mod rejilla;

use super::camara::{hueco, vista};
use super::color_rgba;
use super::puente::{CamaraGpu, Escena, LiquidoGpu, Nodo};
use super::racimo::MAX_RACIMOS;

pub use red::HOLGURA_BURBUJA;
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

/// radios de la gota: lo que asoma, alrededor de ella, el anillo que le pinta el líquido de los
/// enlaces. La gota choca con la vista a esa distancia, para que quepa.
pub const ANILLO: f32 = FORMA.gota_vortice - 1.0;

/// Lo que asoma la burbuja de un racimo más allá de sus celdas pegadas, en mundo: el anillo de su
/// gota (`radio`, el de su nodo) y la holgura de la burbuja aproximada en la CPU. Lo usan la red
/// (qué canales la rozan) y el choque (dónde quedan los bordes de la vista).
pub fn borde_burbuja(radio: f32, factor: f32) -> f32 {
    ANILLO * radio * factor + red::HOLGURA_BURBUJA * factor
}

pub const ALCANCE_FUSION: f32 = 4.0;

fn menor(a: f32, b: f32) -> f32 {
    if b < a { b } else { a }
}

fn mayor(a: f32, b: f32) -> f32 {
    if a < b { b } else { a }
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
    // cada racimo va envuelto en su burbuja, la que el líquido pinta alrededor de sus celdas, que
    // ocupan su nodo entero: la gota del líquido es más pequeña, para que solo asome alrededor, como
    // la del vórtice de nodos. Un nodo sin racimo (o de los que no caben en el cbuffer de los
    // racimos), un círculo, como un nodo de nodos
    let encoge = FORMA.gota_vortice / FORMA.gota;
    liquido.anillo = [ANILLO, FORMA.enlace * factor, 0.0, 0.0];
    for (i, p) in n.iter().enumerate() {
        let gota = p.celdas > 0 && i < MAX_RACIMOS;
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
    // los tubos: la red de canales entre las piezas (`red`)
    let mut na = 0;
    let con_hueco = hueco(escena).is_some();
    for (a, b) in red::tender(n, aristas, factor, hueco(escena), vista(escena), liquido) {
        if na >= MAX_ARISTAS {
            break;
        }
        // un punto de paso (rodeando el hueco) puede quedar fuera de la caja de los nodos: dentro,
        // con su tubo
        for k in [a, b] {
            let p = liquido.nodos[k as usize];
            if con_hueco && red::es_paso(p[3]) {
                let margen = FORMA.enlace * factor + 2.0 / escena.escala;
                caja[0] = menor(caja[0], p[0] - margen);
                caja[1] = menor(caja[1], p[1] - margen);
                caja[2] = mayor(caja[2], p[0] + margen);
                caja[3] = mayor(caja[3], p[1] + margen);
            }
        }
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
    use super::red::{Burbuja, HOLGURA_BURBUJA, JUNTA, corte, hexagono};
    use super::*;
    use crate::colmena::racimo::{ANCHO, CELDA, centros, radio_racimo};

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

    /// El mismo nodo con un racimo (tres celdas): envuelto en su burbuja.
    fn racimo_en(n: Nodo) -> Nodo {
        Nodo { celdas: 3, ..n }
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
        let nodos = [
            racimo_en(nodo(0.0, 0.0, 10.0, 0xff00_00ff)),
            racimo_en(nodo(100.0, 0.0, 10.0, 0x00ff_00ff)),
        ];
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
        let nodos = [
            racimo_en(nodo(0.0, 0.0, 10.0, 0xff00_00ff)),
            racimo_en(nodo(100.0, 0.0, 40.0, 0x00ff_00ff)),
        ];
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

    // ---- la red de canales (`red`) ----

    fn racimo(x: f32, y: f32, celdas: u32, rgba: u32) -> Nodo {
        Nodo {
            x,
            y,
            radio: radio_racimo(celdas),
            rgba,
            celdas,
        }
    }

    /// Los tubos que dibuja el líquido, de índice a índice de `l.nodos`.
    fn tubos_de(nodos: &[Nodo], aristas: &[u32], piezas: &[u32]) -> (Box<LiquidoGpu>, Vec<(u32, u32)>) {
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        let e = escena(nodos.len() as u32);
        assert!(rellenar_liquido(&e, nodos, aristas, piezas, &mut l, &mut caja, true));
        let tubos = (0..l.cuenta[2] as usize)
            .map(|k| (l.aristas[k / 2][(k % 2) * 2], l.aristas[k / 2][(k % 2) * 2 + 1]))
            .collect();
        (l, tubos)
    }

    /// El radio del tubo: lo cerca que puede pasar su eje de una burbuja sin rozarla.
    fn radio_tubo() -> f32 {
        FORMA.cuello * FORMA.enlace
    }

    /// Del centro de un racimo de 5 a su borde por arriba, en la burbuja aproximada: las celdas
    /// tienen la punta arriba.
    fn borde_de_arriba() -> f32 {
        let apotema = (CELDA.alto * ANCHO + CELDA.separacion) * 0.5;
        let arriba = centros(5, CELDA.alto, CELDA.separacion)
            .iter()
            .fold(0.0, |m: f32, c| m.min(c[1]));
        -arriba + apotema / ANCHO + ANILLO * radio_racimo(5) + HOLGURA_BURBUJA
    }

    /// Los lados del hexágono, verticales, a su apotema; las puntas, arriba y abajo, a su radio.
    #[test]
    fn el_hexagono_tiene_la_punta_arriba() {
        let a = 10.0;
        let punta = a / ANCHO;
        assert!(cerca(hexagono([0.0, 0.0], a), -a));
        assert!(cerca(hexagono([a, 0.0], a), 0.0) && cerca(hexagono([-a - 3.0, 0.0], a), 3.0));
        assert!(cerca(hexagono([0.0, -punta], a), 0.0));
        assert!(cerca(hexagono([0.0, punta + 2.0], a), 2.0));
    }

    /// `contiene` da lo mismo que `a_punto(p) < 0` en todo el barrido: burbujas de 0, 1, 7 y 19
    /// celdas, factores muy distintos, y puntos dentro, fuera y en el borde, en las direcciones
    /// de los vértices y en anillos a `cubre`. Con el margen rebajado, un punto de dentro junto
    /// al borde se daría por fuera y esta prueba fallaría.
    #[test]
    fn contiene_coincide_con_a_punto() {
        let mut formas = Vec::new();
        let (mut dentro, mut rechazados) = (0u32, 0u32);
        for &celdas in &[0u32, 1, 7, 19] {
            for &factor in &[0.5f32, 1.0, 1.8, 100.0, 100_000.0] {
                for &centro in &[[0.0f32, 0.0], [123.4, -56.7]] {
                    let p = if celdas == 0 {
                        nodo(centro[0], centro[1], 10.0, 0xffff_ffff)
                    } else {
                        racimo(centro[0], centro[1], celdas, 0xffff_ffff)
                    };
                    let b = Burbuja::de(0, &p, factor, &mut formas);
                    let cubre = b.cubre;
                    let lejos = cubre * 1.001 + 0.1;
                    let mut radios: Vec<f32> = [0.0f32, 0.5, 0.8, 0.9, 0.95, 0.98, 0.99, 0.995, 1.0, 1.005, 1.01, 1.02]
                        .iter()
                        .map(|f| cubre * f)
                        .collect();
                    for d in [-0.3f32, -0.1, 0.1, 0.3] {
                        radios.push(cubre + d);
                    }
                    for k in 0..72 {
                        let ang = (k as f32 * 5.0).to_radians();
                        let dir = [ang.cos(), ang.sin()];
                        for &r in &radios {
                            let q = [centro[0] + dir[0] * r, centro[1] + dir[1] * r];
                            let esperado = b.a_punto(q) < 0.0;
                            assert_eq!(
                                b.contiene(q),
                                esperado,
                                "celdas {celdas} factor {factor} centro {centro:?} punto {q:?} cubre {cubre}"
                            );
                            if esperado {
                                dentro += 1;
                            }
                            let d = [q[0] - b.centro[0], q[1] - b.centro[1]];
                            if d[0] * d[0] + d[1] * d[1] > lejos * lejos {
                                rechazados += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(
            dentro > 1_000 && rechazados > 1_000,
            "dentro {dentro}, rechazados {rechazados}"
        );
        // la burbuja enorme, junto al borde en la dirección de un vértice: el redondeo al formar
        // el cuadrado ya pasa del margen absoluto, y solo el relativo la deja dentro
        let mut formas_enorme = Vec::new();
        let enorme = Burbuja::de(0, &racimo(0.0, 0.0, 3, 0xffff_ffff), 100_000.0, &mut formas_enorme);
        let borde = [-2720752.3, 1571002.9];
        assert!(
            enorme.a_punto(borde) < 0.0,
            "dentro, junto al borde: {}",
            enorme.a_punto(borde)
        );
        assert!(enorme.contiene(borde), "con el margen relativo, también dentro");
    }

    /// Una pieza de varios racimos está en la red en su centro de masa (por celdas): un ancla
    /// detrás de los nodos, de su pieza, con el color medio y la gota mayor, que no es una gota.
    /// Los enlaces entre dos piezas son un solo canal; los de dentro de una pieza, ninguno.
    #[test]
    fn una_pieza_de_varios_racimos_esta_en_su_centro() {
        let nodos = [
            racimo(0.0, 0.0, 4, 0xff00_00ff),
            racimo(300.0, -40.0, 3, 0x00ff_00ff),
            racimo(300.0, 50.0, 6, 0x0000_ffff),
        ];
        let (l, tubos) = tubos_de(&nodos, &[0, 1, 0, 2, 1, 2], &[0, 1, 1]);
        assert_eq!(tubos, vec![(0, 3)]);
        let ancla = l.nodos[3];
        assert!(cerca(ancla[0], 300.0) && cerca(ancla[1], (-40.0 * 3.0 + 50.0 * 6.0) / 9.0));
        let encoge = FORMA.gota_vortice / FORMA.gota;
        assert!(cerca(ancla[2], radio_racimo(6) * encoge), "la gota mayor");
        assert!(cerca(ancla[3], 1.0) && l.colores[3][3] < 0.0, "de su pieza, sin gota");
        assert!(cerca(l.colores[3][1], 3.0 / 9.0) && cerca(l.colores[3][2], 6.0 / 9.0));
    }

    /// Un canal que pasaría por encima de una burbuja ajena pasa por dentro de ella: entra y sale.
    /// Basta con que la roce; un poco más lejos, sigue recto.
    #[test]
    fn el_canal_que_roza_una_burbuja_pasa_por_ella() {
        let con_c_a = |y: f32| {
            let nodos = [
                racimo(-300.0, 0.0, 4, 0xff00_00ff),
                racimo(300.0, 0.0, 4, 0x00ff_00ff),
                racimo(0.0, y, 5, 0x0000_ffff),
            ];
            tubos_de(&nodos, &[0, 1], &[0, 1, 2]).1
        };
        assert_eq!(con_c_a(0.0), vec![(0, 2), (2, 1)], "por medio");
        let roza = borde_de_arriba() + radio_tubo() * 0.5;
        assert_eq!(con_c_a(roza), vec![(0, 2), (2, 1)], "rozando");
        assert_eq!(con_c_a(borde_de_arriba() + radio_tubo() * 2.0), vec![(0, 1)], "lejos");
    }

    /// Con varias burbujas por el camino, en cualquier orden y aunque solo las roce el canal ya
    /// desviado, el camino pasa por todas las que haga falta.
    #[test]
    fn el_camino_pasa_por_todas_las_burbujas_que_roza() {
        let yc = borde_de_arriba() + radio_tubo() * 0.5;
        // el 3, sin racimo, justo encima del tramo del 2 al 1, lejos del recto del 0 al 1
        let r = 5.0;
        let alcance = r * (1.0 + ANILLO) + HOLGURA_BURBUJA;
        let nodos = [
            racimo(-300.0, 0.0, 4, 0xff00_00ff),
            racimo(300.0, 0.0, 4, 0x00ff_00ff),
            racimo(0.0, yc, 5, 0x0000_ffff),
            nodo(150.0, yc * 0.5 + alcance + radio_tubo() * 0.5, r, 0xffff_00ff),
        ];
        assert_eq!(tubos_de(&nodos, &[0, 1], &[0, 1, 2, 3]).1, vec![(0, 2), (2, 3), (3, 1)]);
    }

    /// Un racimo pegado a otra pieza sin estar unido a ella (el arrastrado que sale de su encaje):
    /// su canal hacia una pieza lejana sale recto de él. Antes, su centro quedaba a menos de un tubo
    /// de la burbuja de al lado, ningún tramo suyo valía, el de la otra pieza tampoco (pasaba por la
    /// suya), y el canal daba la vuelta por otra pieza al otro lado de la colmena (Katana,
    /// 2026-12-15; las posiciones, las de su captura).
    #[test]
    fn el_canal_de_un_racimo_pegado_a_otra_pieza_sale_recto() {
        let nodos = [
            racimo(0.0, 0.0, 7, 0xf9e2_afff),
            racimo(39.8, -9.8, 2, 0xcba6_f7ff),
            racimo(333.1, -13.7, 4, 0xfab3_87ff),
            racimo(68.0, 364.6, 10, 0xa6e3_a1ff),
        ];
        let tubos = tubos_de(&nodos, &[3, 0, 0, 1, 1, 2], &[0, 1, 2, 3]).1;
        assert!(tubos.contains(&(1, 2)), "de la morada a la naranja, recto: {tubos:?}");
        assert!(
            !tubos.iter().any(|&(a, b)| a.min(b) == 2 && a.max(b) == 3),
            "sin pasar por la verde: {tubos:?}"
        );
    }

    /// Dos enlaces que van por el mismo sitio comparten el canal: del 0 al 2, por el 1, que está en
    /// medio, y del 0 al 1: dos tramos, no tres.
    #[test]
    fn los_enlaces_por_el_mismo_sitio_comparten_el_canal() {
        let nodos = [
            racimo(0.0, 0.0, 4, 0xff00_00ff),
            racimo(300.0, 0.0, 4, 0x00ff_00ff),
            racimo(600.0, 10.0, 4, 0x0000_ffff),
        ];
        assert_eq!(tubos_de(&nodos, &[0, 2, 0, 1], &[0, 1, 2]).1, vec![(0, 1), (1, 2)]);
    }

    /// Dos canales que se cruzan se unen: en el cruce, una junta en la que acaban los cuatro tramos,
    /// un disco sin gota del color medio. Dos que pasan cerca sin cruzarse, no.
    #[test]
    fn los_canales_que_se_cruzan_se_unen_en_una_junta() {
        let nodos = [
            racimo(-300.0, 0.0, 4, 0xff00_00ff),
            racimo(300.0, 0.0, 4, 0xff00_00ff),
            racimo(0.0, -300.0, 4, 0x0000_ffff),
            racimo(0.0, 300.0, 4, 0x0000_ffff),
        ];
        let (l, tubos) = tubos_de(&nodos, &[0, 1, 2, 3], &[0, 1, 2, 3]);
        assert_eq!(tubos, vec![(0, 4), (4, 1), (2, 4), (4, 3)]);
        let junta = l.nodos[4];
        assert!(cerca(junta[0], 0.0) && cerca(junta[1], 0.0), "en el cruce");
        assert!(cerca(junta[2], JUNTA * FORMA.enlace));
        assert!(cerca(l.colores[4][3], 0.0), "un disco, sin gota");
        assert!(
            cerca(l.colores[4][0], 0.5) && cerca(l.colores[4][2], 0.5),
            "el color medio"
        );
        // el segundo canal, corrido a un lado del primero: no se cruzan
        let mut lejos = nodos;
        lejos[2].x = 400.0;
        lejos[3].x = 400.0;
        assert_eq!(tubos_de(&lejos, &[0, 1, 2, 3], &[0, 1, 2, 3]).1, vec![(0, 1), (2, 3)]);
    }

    /// Generador de escenas al azar, repetible.
    struct Azar(u32);

    impl Azar {
        fn sig(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.0 >> 8) as f32 / (1u32 << 24) as f32
        }
    }

    /// Una escena al azar: hasta 16 racimos sin solaparse, algunos unidos en piezas (pegados a
    /// otro de su pieza), y enlaces al azar.
    fn escena_al_azar(azar: &mut Azar) -> (Vec<Nodo>, Vec<u32>, Vec<u32>) {
        let cuantos = 3 + (azar.sig() * 14.0) as usize;
        let colores = [0xff00_00ff, 0x00ff_00ff, 0x0000_ffff, 0xffff_00ff];
        let mut nodos: Vec<Nodo> = Vec::new();
        let mut piezas: Vec<u32> = Vec::new();
        let ocupa = |n: &Nodo| n.radio * 1.4;
        for i in 0..cuantos {
            let celdas = 1 + (azar.sig() * 9.0) as u32;
            let mut nuevo = racimo(0.0, 0.0, celdas, colores[i % 4]);
            let pegado = i > 0 && azar.sig() < 0.25;
            let mut puesto = false;
            for _ in 0..400 {
                if pegado {
                    let otro = &nodos[i - 1];
                    let ang = azar.sig() * std::f32::consts::TAU;
                    let d = ocupa(otro) + ocupa(&nuevo);
                    nuevo.x = otro.x + d * ang.cos();
                    nuevo.y = otro.y + d * ang.sin();
                } else {
                    nuevo.x = azar.sig() * 1400.0;
                    nuevo.y = azar.sig() * 900.0;
                }
                let solapa = nodos.iter().enumerate().any(|(j, o)| {
                    let junto = pegado && j == i - 1;
                    let d = ((o.x - nuevo.x).powi(2) + (o.y - nuevo.y).powi(2)).sqrt();
                    !junto && d < ocupa(o) + ocupa(&nuevo) + 10.0
                });
                if !solapa {
                    puesto = true;
                    break;
                }
            }
            if !puesto {
                break;
            }
            piezas.push(if pegado { piezas[i - 1] } else { i as u32 });
            nodos.push(nuevo);
        }
        let n = nodos.len() as u32;
        let mut aristas = Vec::new();
        for _ in 0..(n + (azar.sig() * n as f32) as u32) {
            aristas.push((azar.sig() * n as f32) as u32 % n);
            aristas.push((azar.sig() * n as f32) as u32 % n);
        }
        (nodos, aristas, piezas)
    }

    /// En cualquier escena, la red cumple lo que promete:
    /// - ningún canal roza una burbuja ajena (pasa por dentro de ella o no se acerca);
    /// - entre dos piezas hay a lo sumo un canal, y ninguno dentro de una pieza;
    /// - cada pieza tiene un solo punto en la red: todos sus canales salen de él;
    /// - las dos piezas de cada enlace quedan unidas por canales.
    #[test]
    fn la_red_cumple_sus_reglas_en_cualquier_escena() {
        let mut azar = Azar(7);
        // las escenas en que algún canal pasa por una pieza que no es la de su enlace: sin
        // bastantes, la prueba no probaría los caminos
        let mut desviadas = 0;
        // y las que tienen alguna junta: sin bastantes, no probaría los cruces
        let mut con_juntas = 0;
        for escena_n in 0..300 {
            let (nodos, aristas, piezas) = escena_al_azar(&mut azar);
            let (l, tubos) = tubos_de(&nodos, &aristas, &piezas);
            let pieza_de = |k: u32| l.nodos[k as usize][3] as u32;
            let punto = |k: u32| [l.nodos[k as usize][0], l.nodos[k as usize][1]];
            let mut formas = Vec::new();
            let burbujas: Vec<Burbuja> = nodos
                .iter()
                .enumerate()
                .map(|(i, p)| Burbuja::de(i, p, 1.0, &mut formas))
                .collect();
            let mut parejas: Vec<[u32; 2]> = Vec::new();
            let mut su_punto: Vec<(u32, u32)> = Vec::new();
            for &(a, b) in &tubos {
                let (pa, pb) = (pieza_de(a), pieza_de(b));
                assert_ne!(pa, pb, "escena {escena_n}: un canal dentro de una pieza");
                let pareja = [pa.min(pb), pa.max(pb)];
                assert!(!parejas.contains(&pareja), "escena {escena_n}: dos canales {pareja:?}");
                parejas.push(pareja);
                for (i, bu) in burbujas.iter().enumerate() {
                    if piezas[i] == pa || piezas[i] == pb {
                        continue;
                    }
                    let hueco = bu.a_segmento(punto(a), punto(b));
                    assert!(
                        hueco > radio_tubo(),
                        "escena {escena_n}: el canal {a}-{b} roza el racimo {i} ({hueco})"
                    );
                }
                for (p, k) in [(pa, a), (pb, b)] {
                    match su_punto.iter().find(|(q, _)| *q == p) {
                        Some(&(_, otro)) => {
                            assert_eq!(otro, k, "escena {escena_n}: la pieza {p}, por dos sitios")
                        }
                        None => su_punto.push((p, k)),
                    }
                }
            }
            let enlazadas = |p: [u32; 2]| {
                aristas.chunks_exact(2).any(|par| {
                    let (a, b) = (piezas[par[0] as usize], piezas[par[1] as usize]);
                    [a.min(b), a.max(b)] == p
                })
            };
            let de_verdad = |p: [u32; 2]| (p[1] as usize) < nodos.len();
            if parejas.iter().any(|&p| !de_verdad(p)) {
                con_juntas += 1;
            }
            if parejas.iter().any(|&p| de_verdad(p) && !enlazadas(p)) {
                desviadas += 1;
            }
            // la red es plana: dos tubos solo se tocan en un extremo que comparten (una junta, si
            // se cruzaban)
            for (i, &(a, b)) in tubos.iter().enumerate() {
                for &(c, d) in &tubos[i + 1..] {
                    if a == c || a == d || b == c || b == d {
                        continue;
                    }
                    assert!(
                        corte(punto(a), punto(b), punto(c), punto(d)).is_none(),
                        "escena {escena_n}: {a}-{b} cruza {c}-{d} sin junta"
                    );
                }
            }
            // las piezas unidas por canales (las juntas, piezas de un punto)
            let mut grupo: std::collections::HashMap<u32, u32> = Default::default();
            fn raiz(g: &std::collections::HashMap<u32, u32>, x: u32) -> u32 {
                let mut x = x;
                while let Some(&y) = g.get(&x).filter(|&&y| y != x) {
                    x = y;
                }
                x
            }
            for pareja in &parejas {
                let (a, b) = (raiz(&grupo, pareja[0]), raiz(&grupo, pareja[1]));
                if a != b {
                    grupo.insert(a, b);
                }
            }
            for par in aristas.chunks_exact(2) {
                let (pa, pb) = (piezas[par[0] as usize], piezas[par[1] as usize]);
                assert_eq!(
                    raiz(&grupo, pa),
                    raiz(&grupo, pb),
                    "escena {escena_n}: el enlace {par:?} sin canal"
                );
            }
        }
        assert!(desviadas >= 30, "solo {desviadas} escenas con desvíos");
        assert!(con_juntas >= 30, "solo {con_juntas} escenas con cruces");
    }

    /// Un nodo con racimo lleva su burbuja (en `colores.a`, su radio); uno sin celdas, o de los que no
    /// caben en el cbuffer de los racimos, un círculo.
    #[test]
    fn solo_los_racimos_llevan_burbuja() {
        let mut nodos = vec![nodo(0.0, 0.0, 10.0, 0xffff_ffff); MAX_RACIMOS + 2];
        for n in nodos.iter_mut().take(MAX_RACIMOS + 1) {
            n.celdas = 3;
        }
        nodos[1].celdas = 0;
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        rellenar_liquido(
            &escena(MAX_RACIMOS as u32 + 2),
            &nodos,
            &[],
            &[],
            &mut l,
            &mut caja,
            true,
        );
        assert!(l.colores[0][3] > 0.0 && l.colores[MAX_RACIMOS - 1][3] > 0.0);
        assert!(l.colores[1][3] == 0.0, "sin celdas");
        assert!(
            l.colores[MAX_RACIMOS][3] == 0.0 && l.colores[MAX_RACIMOS + 1][3] == 0.0,
            "no caben"
        );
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

    /// Una vista de 400 × 300 a escala 1 con una muesca arriba a la derecha (`hueco`), y dos racimos
    /// unidos: uno arriba a la izquierda de la muesca, otro debajo de ella.
    fn con_muesca(hueco: [f32; 4]) -> (Box<LiquidoGpu>, Vec<(u32, u32)>, [f32; 4]) {
        let e = Escena {
            escala: 1.0,
            factor_radio: 1.0,
            cuenta_nodos: 2,
            ancho: 400,
            alto: 300,
            hueco,
            ..Escena::default()
        };
        let r = radio_racimo(3);
        let nodos = [
            racimo_en(nodo(-20.0, -110.0, r, 0xff00_00ff)),
            racimo_en(nodo(150.0, 80.0, r, 0x0000_ffff)),
        ];
        let mut l = LiquidoGpu::vacio();
        let mut caja = [0.0; 4];
        assert!(rellenar_liquido(&e, &nodos, &[0, 1], &[0, 1], &mut l, &mut caja, true));
        let tubos = (0..l.cuenta[2] as usize)
            .map(|k| (l.aristas[k / 2][(k % 2) * 2], l.aristas[k / 2][(k % 2) * 2 + 1]))
            .collect();
        (l, tubos, caja)
    }

    /// Un canal que cruzaría la muesca la rodea por su esquina, a un tubo y su separación de ella:
    /// ningún tramo pasa por la muesca así ensanchada (Katana, 2026-12-16).
    #[test]
    fn un_canal_que_cruzaria_la_muesca_la_rodea() {
        let hueco = [50.0, -150.0, 200.0, 0.0];
        let (l, tubos, caja) = con_muesca(hueco);
        assert_eq!(tubos.len(), 2, "por un punto de paso: {tubos:?}");
        let paso = tubos[0].1;
        assert_eq!(tubos[1].0, paso);
        let p = l.nodos[paso as usize];
        assert!(red::es_paso(p[3]), "{p:?}");
        let margen = radio_tubo() + HOLGURA_BURBUJA;
        assert!(
            cerca(p[0], hueco[0] - margen) && cerca(p[1], hueco[3] + margen),
            "en la esquina: {p:?}"
        );
        assert_eq!(l.colores[paso as usize][3], 0.0, "una junta: su disco");
        let vedado = [
            hueco[0] - margen,
            hueco[1] - margen,
            hueco[2] + margen,
            hueco[3] + margen,
        ];
        for &(a, b) in &tubos {
            let (pa, pb) = (l.nodos[a as usize], l.nodos[b as usize]);
            assert!(
                !red::cruza([pa[0], pa[1]], [pb[0], pb[1]], vedado),
                "{a}→{b} por la muesca"
            );
        }
        assert!(
            caja[0] <= p[0] && caja[2] >= p[0] && caja[1] <= p[1] && caja[3] >= p[1],
            "en la caja"
        );
    }

    /// Cuando la muesca no estorba (no está, o el canal no la cruza), los canales son los de siempre:
    /// el líquido, idéntico byte a byte al de sin muesca.
    #[test]
    fn sin_estorbar_la_muesca_los_canales_son_los_de_siempre() {
        let (sin, _, caja_sin) = con_muesca([0.0; 4]);
        let (lejos, tubos, caja_lejos) = con_muesca([150.0, -150.0, 200.0, -100.0]);
        assert_eq!(tubos.len(), 1, "recto");
        assert_eq!(caja_sin.map(f32::to_bits), caja_lejos.map(f32::to_bits));
        let bits = |l: &LiquidoGpu| {
            let f = |a: &[[f32; 4]]| a.iter().flatten().map(|x| x.to_bits()).collect::<Vec<u32>>();
            (
                f(&l.nodos),
                f(&l.colores),
                f(&[l.forma, l.cuenta, l.rejilla, l.anillo]),
                l.aristas.to_vec(),
                l.celdas.to_vec(),
                l.indices.to_vec(),
            )
        };
        assert!(bits(&sin) == bits(&lejos), "el mismo líquido");
    }
}
