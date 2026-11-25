//! Con qué choca el líquido y con qué fuerza: las celdas de los otros racimos que tiene cerca, los
//! bordes de la vista y lo que se le acerca, recordado de un fotograma al siguiente.
//!
//! Las otras gotas se ven con su forma de verdad, sus hexágonos, no como un círculo de su misma
//! área: con el círculo, el líquido no tocaba al racimo de al lado donde de verdad lo tocaba (los
//! racimos no se solapan nunca, `choque`), o se metía en él donde no, y entre racimos la gota no se
//! deformaba; contra los bordes, que sí se veían como son, sí (Katana, 2026-11-24).
//!
//! No hay barrido (la pala de nodos, que empujaba por delante lo que un nodo pasaba por encima): los
//! racimos no se atraviesan nunca, así que si el camino de uno cruza la gota de otro es un salto de
//! encaje en encaje, no algo que pase por ella, y la pala arrastraba el líquido por ese camino que no
//! existe y deformaba el racimo al unirse.

use std::collections::HashMap;
use std::sync::Arc;

use super::super::camara::vista;
use super::super::liquido::ANILLO;
use super::super::puente::{Escena, GotaGpu, Nodo};
use super::super::racimo::{ANCHO, CELDA, centros};
use super::FORMA;

/// Celdas de otros racimos que ve el líquido a la vez: las más cercanas a las suyas.
pub const MAX_AJENAS: usize = 32;

/// Empujones que recibe el líquido a la vez: los más fuertes.
pub const MAX_CONTACTOS: usize = 4;

/// Bordes de la vista que no existen: tan lejos que nada llega.
const SIN_BORDE: f32 = 1e3;

/// Mundo: de centro a centro de dos celdas que se tocan, y la apotema de una celda pegada (sin la
/// separación de la pintura), la de la forma de la gota.
const PASO: f32 = CELDA.alto * ANCHO + CELDA.separacion;
const APOTEMA: f32 = PASO * 0.5;

/// Mundo: hasta dónde ve el líquido las celdas ajenas, desde las suyas: lo que se estira al
/// deformarse no llega más lejos.
const CERCA: f32 = 2.0 * PASO;

/// Mundo: a menos de esto de tocarse, lo que se acercan dos racimos es un choque. Los racimos no se
/// solapan (`choque`): se acercan hasta tocarse y paran, así que el choque es lo deprisa que se
/// cierra el hueco justo antes.
const CONTACTO: f32 = 0.5 * PASO;

/// Mundo²: una celda es vecina de otra si queda a menos de un cuarto de PASO de su sitio.
const VECINA2: f32 = (0.25 * PASO) * (0.25 * PASO);

/// Hacia dónde mira cada lado de una celda (con la punta arriba), de 60 en 60 grados: hacia sus seis
/// vecinas, a PASO. El bit k de los lados tapados de una celda ajena es el de este lado.
const LADOS: [[f32; 2]; 6] = [
    [1.0, 0.0],
    [0.5, ANCHO],
    [-0.5, ANCHO],
    [-1.0, 0.0],
    [-0.5, -ANCHO],
    [0.5, -ANCHO],
];

/// La forma de un racimo: los centros de sus celdas (mundo, desde su centro) y lo más lejos que llega.
type Forma = (Arc<[[f32; 2]]>, f32);

/// Lo que se recuerda de un fotograma al siguiente: cuánto se acercaba cada cosa, para saber a qué
/// velocidad choca.
#[derive(Clone, Debug, Default)]
pub struct Contactos {
    nodos: Vec<f32>,
    bordes: [f32; 4],
    /// Los centros de las celdas de un racimo de tantas celdas (mundo, desde su centro).
    formas: HashMap<u32, Forma>,
}

/// Un empujón al líquido: de dónde viene (x, y, unitario) y su fuerza.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Empujon {
    x: f32,
    y: f32,
    fuerza: f32,
}

/// Se queda con los `N` que tengan la `clave` más alta, en orden.
fn quedarse<T: Copy, const N: usize>(lista: &mut [(f32, T); N], clave: f32, valor: T) {
    let Some(sitio) = lista.iter().position(|(c, _)| clave > *c) else {
        return;
    };
    lista.copy_within(sitio..N - 1, sitio + 1);
    lista[sitio] = (clave, valor);
}

/// Lo más lejos que llega una forma desde su centro, con su celda entera.
fn alcance(forma: &[[f32; 2]]) -> f32 {
    forma.iter().map(|p| p[0].hypot(p[1])).fold(0.0, f32::max) + PASO
}

impl Contactos {
    /// La velocidad a la que entra algo que ahora se hunde `hundido`; 0 si no entra.
    fn entrada(antes: &mut f32, hundido: f32, dt: f32) -> f32 {
        let velocidad = if dt > 0.0 && hundido > 0.0 {
            (hundido - antes.max(0.0)) / dt
        } else {
            0.0
        };
        *antes = hundido;
        velocidad.max(0.0)
    }

    /// Los centros de las celdas de un racimo de `celdas` (mundo, desde su centro; sin celdas, una
    /// en el centro) y lo más lejos que llega (`alcance`). Se guardan: se piden cada fotograma.
    fn forma(&mut self, celdas: u32) -> Forma {
        self.formas
            .entry(celdas)
            .or_insert_with(|| {
                let c = if celdas == 0 {
                    vec![[0.0, 0.0]]
                } else {
                    centros(celdas, CELDA.alto, CELDA.separacion)
                };
                let llega = alcance(&c);
                (c.into(), llega)
            })
            .clone()
    }

    /// Rellena las celdas ajenas, los bordes y los empujones para la gota del nodo `vortice`, un
    /// índice de `nodos`, tras `dt` s.
    pub fn rellenar(&mut self, escena: &Escena, nodos: &[Nodo], vortice: usize, dt: f32, g: &mut GotaGpu) {
        let factor = if escena.factor_radio > 0.0 {
            escena.factor_radio
        } else {
            1.0
        };
        let c = nodos[vortice];
        let radio = c.radio * factor;
        // las celdas ajenas cerca: dónde están (mundo, desde el vórtice), lo cerca que quedan de las
        // suyas
        let mut cercanas: Vec<([f32; 2], f32)> = Vec::new();
        let mut fuertes = [(0.0_f32, Empujon::default()); MAX_CONTACTOS];
        self.nodos.resize(nodos.len(), 0.0);
        let bien = radio > 0.0 && radio.is_finite() && c.x.is_finite() && c.y.is_finite();
        if bien {
            let (propias, llega) = self.forma(c.celdas);
            for (i, n) in nodos.iter().enumerate() {
                if i == vortice || !n.x.is_finite() || !n.y.is_finite() {
                    continue;
                }
                let (dx, dy) = (n.x - c.x, n.y - c.y);
                let (suyas, suyo) = self.forma(n.celdas);
                if dx.hypot(dy) > llega + suyo + CERCA {
                    self.nodos[i] = 0.0;
                    continue;
                }
                // sus celdas cerca de las nuestras, y dónde se acercan más las dos formas
                let mut hueco = f32::MAX;
                let mut donde = [0.0, 0.0];
                for q in suyas.iter() {
                    let q = [dx + q[0], dy + q[1]];
                    // la suya más cercana, con el cuadrado de la distancia: la raíz, una vez
                    let mut d2 = f32::MAX;
                    let mut cerca = [0.0, 0.0];
                    for p in propias.iter() {
                        let e = (q[0] - p[0]) * (q[0] - p[0]) + (q[1] - p[1]) * (q[1] - p[1]);
                        if e < d2 {
                            d2 = e;
                            cerca = *p;
                        }
                    }
                    let d = d2.sqrt();
                    if d < hueco {
                        hueco = d;
                        donde = [(q[0] + cerca[0]) * 0.5, (q[1] + cerca[1]) * 0.5];
                    }
                    if d < CERCA + PASO {
                        cercanas.push((q, d));
                    }
                }
                // el choque: lo deprisa que se cierra el hueco entre las dos formas al llegar a
                // tocarse (de celda a celda, PASO es tocarse)
                let hundido = (CONTACTO - (hueco - PASO)) / radio;
                let velocidad = Self::entrada(&mut self.nodos[i], hundido, dt);
                let largo = donde[0].hypot(donde[1]);
                if velocidad > 0.0 && largo > 0.0 {
                    let empujon = Empujon {
                        x: donde[0] / largo,
                        y: donde[1] / largo,
                        fuerza: (velocidad * FORMA.choque).min(FORMA.choque_max),
                    };
                    quedarse(&mut fuertes, empujon.fuerza, empujon);
                }
            }
        }
        // los bordes de la vista, en el orden x0, y0, x1, y1. La gota choca antes, a lo que asoma
        // su anillo (ANILLO) : contra el borde lo tapaba entero
        let mut bordes = [-SIN_BORDE, -SIN_BORDE, SIN_BORDE, SIN_BORDE];
        if let (true, Some(v)) = (bien, vista(escena)) {
            bordes = [
                (v[0] - c.x) / radio + ANILLO,
                (v[1] - c.y) / radio + ANILLO,
                (v[2] - c.x) / radio - ANILLO,
                (v[3] - c.y) / radio - ANILLO,
            ];
            let direcciones = [(-1.0, 0.0), (0.0, -1.0), (1.0, 0.0), (0.0, 1.0)];
            for (k, (x, y)) in direcciones.into_iter().enumerate() {
                let velocidad = Self::entrada(&mut self.bordes[k], 1.0 - bordes[k].abs(), dt);
                if velocidad > 0.0 {
                    let fuerza = (velocidad * FORMA.choque).min(FORMA.choque_max);
                    quedarse(&mut fuertes, fuerza, Empujon { x, y, fuerza });
                }
            }
        }
        g.bordes = bordes;
        // las más cercanas a las suyas, y por qué lados tocan otra celda ajena (la de su racimo o la
        // de otro pegado): por ahí no se sale, se saldría dentro de la otra. Las vecinas de una celda
        // a menos de CERCA quedan a menos de CERCA + PASO: están todas en `cercanas`
        let mut ajenas = [(f32::MIN, [0.0_f32; 4]); MAX_AJENAS];
        for &(q, d) in cercanas.iter().filter(|c| c.1 < CERCA) {
            let mut tapados = 0_u32;
            for (k, lado) in LADOS.iter().enumerate() {
                let vecina = [q[0] + PASO * lado[0], q[1] + PASO * lado[1]];
                let hay = cercanas
                    .iter()
                    .any(|(o, ..)| (o[0] - vecina[0]).powi(2) + (o[1] - vecina[1]).powi(2) < VECINA2);
                if hay {
                    tapados |= 1 << k;
                }
            }
            let celda = [q[0] / radio, q[1] / radio, tapados as f32, 0.0];
            quedarse(&mut ajenas, -d, celda);
        }
        let cuantas = ajenas.iter().filter(|(c, _)| *c > f32::MIN).count();
        g.inercia[2] = if bien { APOTEMA / radio } else { 0.0 };
        g.inercia[3] = cuantas as f32;
        g.ajenas = [[0.0; 4]; MAX_AJENAS];
        for (k, (_, celda)) in ajenas.into_iter().enumerate().take(cuantas) {
            g.ajenas[k] = celda;
        }
        for (destino, (_, e)) in g.contactos.iter_mut().zip(fuertes) {
            *destino = [e.x, e.y, e.fuerza, 0.0];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::racimo::radio_racimo;
    use super::super::prueba::{DT, escena, nodo};
    use super::*;

    fn racimo(x: f32, y: f32, celdas: u32) -> Nodo {
        Nodo {
            celdas,
            ..nodo(x, y, radio_racimo(celdas))
        }
    }

    fn rellenar(c: &mut Contactos, e: &Escena, nodos: &[Nodo]) -> GotaGpu {
        let mut g = GotaGpu::default();
        c.rellenar(e, nodos, 0, DT, &mut g);
        g
    }

    fn ajena(g: &GotaGpu, k: usize) -> [f32; 2] {
        [g.ajenas[k][0], g.ajenas[k][1]]
    }

    #[test]
    fn por_donde_toca_otra_celda_ajena_no_se_sale() {
        // dos racimos de una celda pegados entre sí, los dos tocando al vórtice: cada uno tiene tapado
        // el lado por el que toca al otro, aunque sean de racimos distintos, y el del vórtice, libre
        let nodos = [
            racimo(0.0, 0.0, 1),
            racimo(PASO, 0.0, 1),
            racimo(0.5 * PASO, ANCHO * PASO, 1),
        ];
        let g = rellenar(&mut Contactos::default(), &escena(), &nodos);
        assert_eq!(g.inercia[3], 2.0);
        assert_eq!(
            g.ajenas[0][2], 4.0,
            "la de la derecha: tapada arriba a la izquierda (bit 2)"
        );
        assert_eq!(g.ajenas[1][2], 32.0, "la de arriba: tapada abajo a la derecha (bit 5)");
    }

    #[test]
    fn un_racimo_lejos_no_se_ve() {
        let g = rellenar(
            &mut Contactos::default(),
            &escena(),
            &[racimo(0.0, 0.0, 7), racimo(400.0, 0.0, 7)],
        );
        assert_eq!(g.inercia[3], 0.0);
    }

    #[test]
    fn un_racimo_al_lado_se_ve_con_sus_celdas_en_radios() {
        // dos celdas sueltas, una al lado de la otra: tocándose
        let nodos = [racimo(0.0, 0.0, 1), racimo(PASO, 0.0, 1)];
        let g = rellenar(&mut Contactos::default(), &escena(), &nodos);
        let radio = radio_racimo(1);
        assert_eq!(g.inercia[3], 1.0);
        assert_eq!(ajena(&g, 0), [PASO / radio, 0.0]);
        assert_eq!(g.inercia[2], APOTEMA / radio, "la apotema de las celdas, en radios");
    }

    #[test]
    fn de_un_racimo_grande_solo_las_celdas_cercanas_y_en_orden() {
        let g = rellenar(
            &mut Contactos::default(),
            &escena(),
            &[racimo(0.0, 0.0, 1), racimo(3.0 * PASO, 0.0, 10)],
        );
        let cuantas = g.inercia[3] as usize;
        assert!(cuantas > 0 && cuantas < 10, "{cuantas}");
        let radio = radio_racimo(1);
        for k in 0..cuantas {
            let p = ajena(&g, k);
            assert!(p[0].hypot(p[1]) * radio < CERCA + 1e-3, "{p:?}");
        }
        for k in 1..cuantas {
            let (a, b) = (ajena(&g, k - 1), ajena(&g, k));
            assert!(
                a[0].hypot(a[1]) <= b[0].hypot(b[1]) + 1e-5,
                "la primera, la más cercana"
            );
        }
    }

    #[test]
    fn se_quedan_las_celdas_mas_cercanas() {
        let mut nodos = vec![racimo(0.0, 0.0, 10)];
        for i in 0..6 {
            let a = i as f32 * std::f32::consts::TAU / 6.0;
            nodos.push(racimo(2.5 * PASO * a.cos(), 2.5 * PASO * a.sin(), 10));
        }
        let g = rellenar(&mut Contactos::default(), &escena(), &nodos);
        assert_eq!(g.inercia[3], MAX_AJENAS as f32);
    }

    #[test]
    fn sin_vista_no_hay_bordes_y_con_vista_si() {
        let nodos = [nodo(100.0, 50.0, 10.0), nodo(500.0, 0.0, 10.0)];
        let g = rellenar(&mut Contactos::default(), &escena(), &nodos);
        assert_eq!(g.bordes[2], SIN_BORDE);
        let e = Escena {
            ancho: 400,
            alto: 200,
            ..escena()
        };
        let g = rellenar(&mut Contactos::default(), &e, &nodos);
        // la vista va de -200 a 200 y de -100 a 100, y el vórtice mide 10: a lo que asoma su anillo
        // antes
        let esperado = [-30.0 + ANILLO, -15.0 + ANILLO, 10.0 - ANILLO, 5.0 - ANILLO];
        assert!(
            g.bordes.iter().zip(esperado).all(|(a, b)| (a - b).abs() < 1e-5),
            "{:?}",
            g.bordes
        );
    }

    #[test]
    fn solo_choca_lo_que_se_acerca_al_tocarse() {
        let mut c = Contactos::default();
        let e = escena();
        let lejos = rellenar(&mut c, &e, &[racimo(0.0, 0.0, 1), racimo(3.0 * PASO, 0.0, 1)]);
        assert_eq!(lejos.contactos[0][2], 0.0, "aún lejos");

        let llega = rellenar(&mut c, &e, &[racimo(0.0, 0.0, 1), racimo(PASO, 0.0, 1)]);
        assert_eq!((llega.contactos[0][0], llega.contactos[0][1]), (1.0, 0.0));
        assert!(llega.contactos[0][2] > 0.0);

        let quieto = rellenar(&mut c, &e, &[racimo(0.0, 0.0, 1), racimo(PASO, 0.0, 1)]);
        assert_eq!(quieto.contactos[0][2], 0.0, "pegados y quietos: no choca");

        let sale = rellenar(&mut c, &e, &[racimo(0.0, 0.0, 1), racimo(1.2 * PASO, 0.0, 1)]);
        assert_eq!(sale.contactos[0][2], 0.0, "separándose");
    }

    #[test]
    fn el_choque_tiene_tope() {
        let mut c = Contactos::default();
        let e = escena();
        rellenar(&mut c, &e, &[racimo(0.0, 0.0, 1), racimo(5.0 * PASO, 0.0, 1)]);
        let g = rellenar(&mut c, &e, &[racimo(0.0, 0.0, 1), racimo(PASO, 0.0, 1)]);
        assert_eq!(g.contactos[0][2], FORMA.choque_max);
    }

    #[test]
    fn un_borde_tambien_choca() {
        let mut c = Contactos::default();
        let e = Escena {
            ancho: 100,
            alto: 100,
            ..escena()
        };
        rellenar(&mut c, &e, &[nodo(0.0, 0.0, 10.0), nodo(0.0, -300.0, 1.0)]);
        let a = rellenar(&mut c, &e, &[nodo(45.0, 0.0, 10.0), nodo(0.0, -300.0, 1.0)]);
        assert_eq!((a.contactos[0][0], a.contactos[0][1]), (1.0, 0.0), "el de la derecha");
        assert!(a.contactos[0][2] > 0.0);
    }

    #[test]
    fn lo_que_no_es_finito_no_llega() {
        let nodos = [
            racimo(0.0, 0.0, 3),
            racimo(f32::NAN, 0.0, 3),
            racimo(0.0, f32::INFINITY, 3),
        ];
        let g = rellenar(&mut Contactos::default(), &escena(), &nodos);
        assert_eq!(g.inercia[3], 0.0);
        assert_eq!(g.contactos[0][2], 0.0);
    }
}
