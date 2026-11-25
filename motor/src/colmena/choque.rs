//! Los racimos no se superponen: dos hexágonos de racimos distintos nunca quedan más cerca que dos
//! vecinos de un mismo racimo (la separación de la colmena). Es el choque de nodos (`nodos/choque.rs`)
//! con otra prueba de solape: allí, círculos; aquí, los hexágonos de cada racimo. Corrige las
//! posiciones directamente, como `forceCollide` de d3 pero sin depender de ninguna velocidad: actúa
//! también al arrastrar. Los racimos son rígidos: se aparta el nodo entero.
//!
//! Dos hexágonos iguales con la punta arriba se solapan si la diferencia de sus centros cae dentro
//! de un hexágono del doble de tamaño (su suma de Minkowski); con la separación, de apotema el paso
//! entre celdas. Salir de él por la cara más cercana es lo mínimo que hay que moverlos.

use std::collections::HashMap;

use super::camara::vista;
use super::puente::{Escena, Nodo};
use super::racimo::{ANCHO, CELDA, centros};

/// Pasadas por llamada: apartar un par puede montar a uno sobre otro, o sacarlo de la vista, y la
/// pasada siguiente lo arregla.
pub const PASADAS: usize = 8;

/// Lo que se mueve un nodo al volver a la vista sin contar como devuelto por el borde (mundo): los
/// redondeos.
const HOLGURA_BORDE: f32 = 0.01;

/// Lo que dos racimos se pueden tocar sin contar como solape (mundo): apartarlos justo hasta tocarse
/// deja redondeos de unas cienmilésimas que, sin esto, no acaban nunca.
const HOLGURA_CHOQUE: f32 = 1e-3;

/// Las normales de las caras de un hexágono con la punta arriba: de 60 en 60 grados desde la
/// horizontal (sus lados verticales).
const NORMALES: [[f32; 2]; 6] = [
    [1.0, 0.0],
    [0.5, ANCHO],
    [-0.5, ANCHO],
    [-1.0, 0.0],
    [-0.5, -ANCHO],
    [0.5, -ANCHO],
];

/// Lo que guarda el choque de un fotograma al siguiente: las celdas de cada racimo ya tejidas.
#[derive(Debug, Default)]
pub struct ChoqueRacimos {
    formas: HashMap<u32, Vec<[f32; 2]>>,
}

/// Ver el puente.
pub fn choque_racimos() -> Box<ChoqueRacimos> {
    Box::default()
}

/// Un racimo para el choque: sus celdas alrededor de su nodo (mundo) y lo que cubre desde su centro.
struct Racimo {
    celdas: Vec<[f32; 2]>,
    radio: f32,
}

impl ChoqueRacimos {
    /// Ver el puente. Aparta los racimos que se superponen. `arrastrado`: el índice + 1 del que lleva
    /// el cursor (0, ninguno). Ese no se mueve, salvo contra uno que el borde acaba de devolver,
    /// porque ese no tiene adónde ir: entonces cede él. Con la vista de la escena, un racimo que un
    /// choque mueve vuelve a ella con toda su pieza (en nodos, los que ya estaban fuera no se tocaban;
    /// aquí, una pieza que quedaba fuera se quedaba así para siempre). Los nodos
    /// sin celdas no chocan. `piezas`, la pieza de cada racimo (`UnionRacimos::piezas`): se aparta la
    /// pieza entera, y los de una misma pieza no chocan. Devuelve si quedaron sin superponerse.
    pub fn separar(&mut self, escena: &Escena, nodos: &mut [Nodo], arrastrado: u32, piezas: &[u32]) -> bool {
        let n = (escena.cuenta_nodos as usize).min(nodos.len());
        // la pieza de cada racimo (`UnionRacimos::piezas`); sin ella, cada uno la suya
        let pieza: Vec<usize> = (0..n).map(|k| piezas.get(k).map_or(k, |&p| p as usize)).collect();
        let arrastrado = (arrastrado as usize).checked_sub(1).filter(|&k| k < n);
        let nodos = &mut nodos[..n];
        let factor = if escena.factor_radio > 0.0 {
            escena.factor_radio
        } else {
            1.0
        };
        let bien = |p: &Nodo| p.x.is_finite() && p.y.is_finite();
        let racimos: Vec<Option<Racimo>> = nodos
            .iter()
            .map(|p| {
                if p.celdas == 0 || !bien(p) {
                    return None;
                }
                let forma = self
                    .formas
                    .entry(p.celdas)
                    .or_insert_with(|| centros(p.celdas, CELDA.alto, CELDA.separacion));
                let celdas: Vec<[f32; 2]> = forma.iter().map(|c| [c[0] * factor, c[1] * factor]).collect();
                let radio = celdas.iter().map(|c| c[0].hypot(c[1])).fold(0.0, f32::max) + CELDA.alto * 0.5 * factor;
                Some(Racimo { celdas, radio })
            })
            .collect();
        let radios: Vec<f32> = racimos.iter().map(|r| r.as_ref().map_or(0.0, |r| r.radio)).collect();
        // la apotema de la suma de dos celdas: el paso entre dos vecinas
        let paso = (CELDA.alto * ANCHO + CELDA.separacion) * factor;
        let v = vista(escena);
        let mut movidos = vec![false; n];
        let mut acotados = vec![false; n];
        for _ in 0..PASADAS {
            let solapes = apartar(nodos, &racimos, &pieza, paso, arrastrado, &acotados, &mut movidos);
            let fuera = match v {
                Some(v) => acotar(nodos, &radios, &pieza, &movidos, arrastrado, v, &mut acotados),
                None => false,
            };
            if !solapes && !fuera {
                return true;
            }
        }
        false
    }
}

/// Si `d` cae dentro del hexágono de apotema `paso` centrado en el origen (con la holgura).
pub(super) fn dentro(d: [f32; 2], paso: f32) -> bool {
    NORMALES
        .iter()
        .all(|n| n[0] * d[0] + n[1] * d[1] < paso - HOLGURA_CHOQUE)
}

/// Direcciones en que se prueba a apartar dos racimos: de 15 en 15 grados.
const DIRECCIONES: usize = 24;

/// Lo mínimo que hay que mover `p` (lo que va del primer racimo al segundo) para que ningún par de
/// sus celdas se solape, y hacia dónde; None si no se solapan. `pares`, lo que va de cada celda del
/// segundo a cada una del primero: se solapan si `p` cae en el hexágono de apotema `paso` de alguno.
/// Las posiciones con solape son la unión de esos hexágonos, y salir de ella por el camino más corto
/// es lo justo: en cada dirección, de hexágono en hexágono hasta quedar fuera de todos, y la más
/// corta. A igualdad, la que más se aleja en la dirección de `p`, para que no salte de lado
fn salida(p: [f32; 2], pares: &[[f32; 2]], paso: f32) -> Option<(f32, [f32; 2])> {
    let metido = |s: [f32; 2]| pares.iter().find(|q| dentro([s[0] - q[0], s[1] - q[1]], paso)).copied();
    metido(p)?;
    let largo = p[0].hypot(p[1]);
    let hacia = if largo > 1e-4 {
        [p[0] / largo, p[1] / largo]
    } else {
        [1.0, 0.0]
    };
    let mut mejor: Option<(f32, [f32; 2], f32)> = None;
    for k in 0..DIRECCIONES {
        let a = k as f32 * std::f32::consts::TAU / DIRECCIONES as f32;
        let u = [a.cos(), a.sin()];
        let mut t = 0.0;
        for _ in 0..4 * pares.len() + 4 {
            let s = [p[0] + u[0] * t, p[1] + u[1] * t];
            let Some(q) = metido(s) else { break };
            // salir de ese hexágono por donde va el rayo: la primera cara que cruza
            let d = [s[0] - q[0], s[1] - q[1]];
            let sale = NORMALES
                .iter()
                .filter(|n| n[0] * u[0] + n[1] * u[1] > 1e-6)
                .map(|n| (paso - (n[0] * d[0] + n[1] * d[1])) / (n[0] * u[0] + n[1] * u[1]))
                .fold(f32::INFINITY, f32::min);
            t += sale.max(0.0) + HOLGURA_CHOQUE;
        }
        let alineada = u[0] * hacia[0] + u[1] * hacia[1];
        let gana = match mejor {
            None => true,
            Some((mt, _, ma)) => t < mt - 1e-3 || ((t - mt).abs() <= 1e-3 && alineada > ma),
        };
        if gana {
            mejor = Some((t, u, alineada));
        }
    }
    mejor.map(|(t, u, _)| (t, u))
}

/// Una pasada: cada par de piezas que se superpone se aparta lo justo para que ninguna celda de una
/// se solape con ninguna de la otra (`salida`, con las celdas de las dos piezas enteras), a medias,
/// salvo que una sea la del arrastrado o esté contra el borde. Por piezas enteras: por racimos, una
/// pieza que deshacía el solape de un par metía más a fondo otro par suyo, y no acababa; y apartar
/// un racimo solo deshacía su pieza, que la unión volvía a juntar. Marca en `movidos` los que apartó y
/// devuelve si había alguno.
fn apartar(
    nodos: &mut [Nodo],
    racimos: &[Option<Racimo>],
    pieza: &[usize],
    paso: f32,
    arrastrado: Option<usize>,
    acotados: &[bool],
    movidos: &mut [bool],
) -> bool {
    let n = nodos.len();
    // cada pieza, por su primer racimo: sus celdas desde él y lo que cubre
    let mut cuerpos: Vec<(usize, Vec<[f32; 2]>, f32)> = Vec::new();
    for r in 0..n {
        if pieza[r] != r {
            continue;
        }
        let (mut celdas, mut radio) = (Vec::new(), 0.0_f32);
        for (k, rk) in racimos.iter().enumerate() {
            let Some(rk) = rk.as_ref().filter(|_| pieza[k] == r) else {
                continue;
            };
            let d = [nodos[k].x - nodos[r].x, nodos[k].y - nodos[r].y];
            celdas.extend(rk.celdas.iter().map(|c| [d[0] + c[0], d[1] + c[1]]));
            radio = radio.max(d[0].hypot(d[1]) + rk.radio);
        }
        if !celdas.is_empty() {
            cuerpos.push((r, celdas, radio));
        }
    }
    let mut solapes = false;
    for (x, (ra, ca, rad_a)) in cuerpos.iter().enumerate() {
        for (rb, cb, rad_b) in &cuerpos[x + 1..] {
            let (pa, pb) = (*ra, *rb);
            let (dx, dy) = (nodos[pb].x - nodos[pa].x, nodos[pb].y - nodos[pa].y);
            let lejos = rad_a + rad_b + paso;
            if dx * dx + dy * dy >= lejos * lejos {
                continue;
            }
            // lo que va de cada celda de la segunda a cada una de la primera: con `p` dentro del
            // hexágono de alguno, ese par se solapa
            let pares: Vec<[f32; 2]> = ca
                .iter()
                .flat_map(|a| cb.iter().map(move |b| [a[0] - b[0], a[1] - b[1]]))
                .collect();
            let Some((falta, [ux, uy])) = salida([dx, dy], &pares, paso) else {
                continue;
            };
            // contra una pieza que el borde acaba de devolver cede la otra entera, aunque sea la del
            // arrastrado; si no, la del arrastrado no cede
            let acotada = |pz: usize| (0..n).any(|k| pieza[k] == pz && acotados[k]);
            let del_arrastrado = |pz: usize| arrastrado.is_some_and(|a| pieza[a] == pz);
            let (wa, wb) = match (acotada(pa), acotada(pb)) {
                (false, true) => (1.0, 0.0),
                (true, false) => (0.0, 1.0),
                _ if del_arrastrado(pa) => (0.0, 1.0),
                _ if del_arrastrado(pb) => (1.0, 0.0),
                _ => (0.5, 0.5),
            };
            for k in 0..n {
                let w = if pieza[k] == pa {
                    -wa
                } else if pieza[k] == pb {
                    wb
                } else {
                    continue;
                };
                nodos[k].x += ux * falta * w;
                nodos[k].y += uy * falta * w;
                movidos[k] |= w != 0.0;
            }
            solapes = true;
        }
    }
    solapes
}

/// Devuelve a la vista, con todo su racimo dentro, los nodos que un choque apartó (el arrastrado
/// lo lleva `UnionRacimos`), con su pieza entera, y marca en `acotados` los que movió más que la
/// holgura. Devuelve si movió alguno.
fn acotar(
    nodos: &mut [Nodo],
    radios: &[f32],
    pieza: &[usize],
    movidos: &[bool],
    arrastrado: Option<usize>,
    v: [f32; 4],
    acotados: &mut [bool],
) -> bool {
    let mut movido = false;
    for k in 0..nodos.len() {
        if !movidos[k] || arrastrado.is_some_and(|a| pieza[a] == pieza[k]) {
            continue;
        }
        let (r, p) = (radios[k], nodos[k]);
        let (x, y) = (acotar_eje(p.x, v[0] + r, v[2] - r), acotar_eje(p.y, v[1] + r, v[3] - r));
        let (mx, my) = (x - p.x, y - p.y);
        if mx.abs() <= HOLGURA_BORDE && my.abs() <= HOLGURA_BORDE {
            (nodos[k].x, nodos[k].y) = (x, y);
            continue;
        }
        for m in 0..nodos.len() {
            if pieza[m] == pieza[k] {
                nodos[m].x += mx;
                nodos[m].y += my;
                acotados[m] = true;
            }
        }
        movido = true;
    }
    movido
}

/// `x` dentro de [desde, hasta]; si no cabe, en medio.
fn acotar_eje(x: f32, desde: f32, hasta: f32) -> f32 {
    if desde <= hasta {
        x.clamp(desde, hasta)
    } else {
        (desde + hasta) * 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nodo(x: f32, y: f32, celdas: u32) -> Nodo {
        Nodo {
            x,
            y,
            radio: 1.0,
            rgba: 0xffff_ffff,
            celdas,
        }
    }

    /// Sin vista: solo el choque.
    fn escena(cuantos: u32) -> Escena {
        Escena {
            escala: 1.0,
            factor_radio: 1.0,
            cuenta_nodos: cuantos,
            ..Escena::default()
        }
    }

    fn paso() -> f32 {
        CELDA.alto * ANCHO + CELDA.separacion
    }

    /// Ningún par de celdas de racimos distintos más cerca que dos vecinas de un racimo.
    fn sin_superponerse(nodos: &[Nodo]) -> bool {
        let celdas = |p: &Nodo| -> Vec<[f32; 2]> {
            centros(p.celdas, CELDA.alto, CELDA.separacion)
                .into_iter()
                .map(|c| [p.x + c[0], p.y + c[1]])
                .collect()
        };
        (0..nodos.len()).all(|i| {
            (i + 1..nodos.len()).all(|j| {
                celdas(&nodos[i]).iter().all(|a| {
                    celdas(&nodos[j])
                        .iter()
                        .all(|b| !dentro([b[0] - a[0], b[1] - a[1]], paso() - 1e-2))
                })
            })
        })
    }

    #[test]
    fn dos_que_se_superponen_se_apartan_hasta_tocarse() {
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(10.0, 0.0, 7)];
        assert!(ChoqueRacimos::default().separar(&escena(2), &mut nodos, 0, &[]));
        assert!(sin_superponerse(&nodos));
        // a medias : su punto medio no se mueve
        assert!(
            (nodos[0].x + nodos[1].x - 10.0).abs() < 1e-3 && (nodos[0].y + nodos[1].y).abs() < 1e-3,
            "{nodos:?}"
        );
        // y justo hasta tocarse: un poco más cerca, ya se solapan
        let mut cerca = nodos;
        cerca[1].x -= (cerca[1].x - cerca[0].x) * 0.02;
        cerca[1].y -= (cerca[1].y - cerca[0].y) * 0.02;
        assert!(!sin_superponerse(&cerca), "{:?}", nodos);
    }

    #[test]
    fn los_que_no_se_superponen_no_cambian() {
        let mut nodos = [nodo(0.0, 0.0, 5), nodo(400.0, 0.0, 3)];
        let antes = nodos;
        assert!(ChoqueRacimos::default().separar(&escena(2), &mut nodos, 0, &[]));
        assert_eq!(nodos, antes);
    }

    #[test]
    fn el_arrastrado_no_se_mueve() {
        let mut nodos = [nodo(0.0, 0.0, 10), nodo(20.0, 5.0, 3)];
        ChoqueRacimos::default().separar(&escena(2), &mut nodos, 1, &[]);
        assert_eq!((nodos[0].x, nodos[0].y), (0.0, 0.0));
        assert!(sin_superponerse(&nodos));
    }

    #[test]
    fn encima_exacto_se_apartan_igual_siempre() {
        let mut a = [nodo(0.0, 0.0, 3), nodo(0.0, 0.0, 3)];
        let mut b = a;
        ChoqueRacimos::default().separar(&escena(2), &mut a, 0, &[]);
        ChoqueRacimos::default().separar(&escena(2), &mut b, 0, &[]);
        assert_eq!(a, b);
        assert!(sin_superponerse(&a));
    }

    #[test]
    fn un_monton_queda_sin_superponerse() {
        let mut nodos: Vec<Nodo> = (0..6)
            .map(|k| nodo(k as f32 * 7.0, (k % 2) as f32 * 5.0, [5, 3, 10, 7, 2, 4][k]))
            .collect();
        let mut choque = ChoqueRacimos::default();
        for _ in 0..20 {
            if choque.separar(&escena(6), &mut nodos, 0, &[]) {
                break;
            }
        }
        assert!(sin_superponerse(&nodos));
    }

    #[test]
    fn un_choque_no_saca_de_la_vista() {
        let e = Escena {
            ancho: 400,
            alto: 300,
            ..escena(2)
        };
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(150.0, 0.0, 7)];
        let mut choque = ChoqueRacimos::default();
        for _ in 0..20 {
            if choque.separar(&e, &mut nodos, 1, &[]) {
                break;
            }
        }
        let v = vista(&e).expect("hay vista");
        assert!(nodos.iter().all(|p| p.x >= v[0] && p.x <= v[2]));
    }
}
