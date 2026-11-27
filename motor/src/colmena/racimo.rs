//! Los racimos de hexágonos: cada nodo de la colmena es un racimo de celdas, tejido como la colmena
//! de pestañas de CORTEX (`M-X64/lib/pestanas/nodos.dart`, `formaColmena`): filas que suben de una en
//! una, siguen iguales y bajan de una en una, que es un polígono convexo sea cual sea el número de
//! celdas, y de esas formas la más compacta. Con 7, 19 o 37 celdas, el hexágono. Las celdas, con la
//! punta arriba.
//!
//! Aquí, la forma (`forma_colmena`), dónde cae cada celda alrededor del centro de su nodo, que es su
//! centro de masa (`centros`), y el cbuffer `RacimosGpu` que lee la pintura de los racimos.

use std::collections::HashMap;

use super::color_rgba;
use super::liquido::MAX_GOTAS;
use super::puente::{Escena, Nodo, RacimosGpu};

/// Racimos que caben en el cbuffer de los racimos (Katana, 2026-11-27: 128, para que quepan los
/// grupos de pestañas de CORTEX). Los primeros `MAX_GOTAS` los pinta su gota; los demás, sin gota,
/// la pasada de los racimos, rígidos, sobre el círculo que les pone el líquido.
pub const MAX_RACIMOS: usize = 128;

/// Celdas que caben en el cbuffer, entre todos los racimos.
pub const MAX_CELDAS: usize = 512;

/// Las medidas de una celda, en mundo: las de la colmena de CORTEX (36, 3 y 3 px) en el visor, que
/// pinta a 1,5 px por unidad de mundo.
pub struct MedidasCelda {
    /// De punta a punta.
    pub alto: f32,
    /// Entre dos celdas vecinas.
    pub separacion: f32,
    /// El radio de sus esquinas.
    pub esquina: f32,
}

pub const CELDA: MedidasCelda = MedidasCelda {
    alto: 24.0,
    separacion: 2.0,
    esquina: 2.0,
};

/// √3 / 2: el ancho de una celda con la punta arriba, en altos.
pub const ANCHO: f32 = 0.866_025_4;

/// Una forma de colmena: sus filas de arriba abajo, cuántas celdas tiene cada una y dónde empieza,
/// en pasos de celda (de medio en medio: cada fila va corrida media celda de la de encima).
#[derive(Clone, Debug, PartialEq)]
pub struct Forma {
    pub largos: Vec<u32>,
    pub inicios: Vec<f32>,
}

/// La forma de filas que suben de una en una desde `a` hasta `ancho`, siguen `iguales` filas de
/// `ancho` y bajan de una en una hasta `b`. Subir ensancha media celda a cada lado y bajar la quita;
/// entre dos filas iguales el borde va en zigzag, media celda a un lado y media al otro: un lado
/// vertical. Así el contorno gira siempre hacia el mismo lado: es un polígono convexo.
pub fn forma_filas(a: u32, ancho: u32, iguales: u32, b: u32) -> Forma {
    let mut largos: Vec<u32> = (a..ancho).collect();
    largos.extend(std::iter::repeat_n(ancho, iguales as usize));
    largos.extend((b..ancho).rev());
    let mut inicios = vec![0.0_f32];
    let mut derecha = true;
    for i in 1..largos.len() {
        let paso = match largos[i].cmp(&largos[i - 1]) {
            std::cmp::Ordering::Greater => -0.5,
            std::cmp::Ordering::Less => 0.5,
            std::cmp::Ordering::Equal => {
                let p = if derecha { 0.5 } else { -0.5 };
                derecha = !derecha;
                p
            }
        };
        inicios.push(inicios[i - 1] + paso);
    }
    Forma { largos, inicios }
}

/// Cuántos pares de celdas vecinas hay: en la misma fila y entre filas seguidas (vecinas a media
/// celda). Cuantos más, más compacta la forma.
pub fn vecindades(f: &Forma) -> u32 {
    let mut n = 0;
    for i in 0..f.largos.len() {
        n += f.largos[i] - 1;
        if i + 1 == f.largos.len() {
            continue;
        }
        for j in 0..f.largos[i] {
            for k in 0..f.largos[i + 1] {
                if ((f.inicios[i] + j as f32) - (f.inicios[i + 1] + k as f32)).abs() == 0.5 {
                    n += 1;
                }
            }
        }
    }
    n
}

/// Lo ancho que es una forma, en pasos de celda, y lo alto, en filas.
pub fn tamano_forma(f: &Forma) -> (f32, u32) {
    let (mut izquierda, mut derecha) = (f32::INFINITY, f32::NEG_INFINITY);
    for (largo, inicio) in f.largos.iter().zip(&f.inicios) {
        izquierda = izquierda.min(*inicio);
        derecha = derecha.max(inicio + *largo as f32 - 1.0);
    }
    (derecha - izquierda + 1.0, f.largos.len() as u32)
}

/// La forma más compacta para `n` celdas: de todas las de filas (subida, iguales, bajada) con `n`
/// celdas, la de más vecindades; a igualdad, la más cuadrada (con la celda de punta arriba) y luego
/// la de subida y bajada más parejas. Con 7, 19 o 37, el hexágono. Como en la colmena de CORTEX.
pub fn forma_colmena(n: u32) -> Forma {
    let mut mejor: Option<(Forma, u32, f32, u32)> = None;
    for ancho in 1..=n {
        for a in 1..=ancho {
            let subida = (a + ancho - 1) * (ancho - a) / 2;
            if subida > n - ancho {
                continue;
            }
            for b in 1..=ancho {
                let bajada = (b + ancho - 1) * (ancho - b) / 2;
                let Some(resto) = n.checked_sub(subida + bajada) else {
                    continue;
                };
                if resto < ancho || resto % ancho != 0 {
                    continue;
                }
                let f = forma_filas(a, ancho, resto / ancho, b);
                let v = vecindades(&f);
                let (t_ancho, t_alto) = tamano_forma(&f);
                // en altos de celda: el ancho de una celda es √3 / 2, y cada fila añade 3 / 4
                let cuadrado = (t_ancho * ANCHO - (0.75 * (t_alto as f32 - 1.0) + 1.0)).abs();
                let pareja = a.abs_diff(b);
                let gana = match &mejor {
                    None => true,
                    Some((_, mv, mc, mp)) => {
                        v > *mv
                            || (v == *mv && (cuadrado < mc - 1e-6 || ((cuadrado - mc).abs() <= 1e-6 && pareja < *mp)))
                    }
                };
                if gana {
                    mejor = Some((f, v, cuadrado, pareja));
                }
            }
        }
    }
    mejor.map_or(
        Forma {
            largos: Vec::new(),
            inicios: Vec::new(),
        },
        |(f, ..)| f,
    )
}

/// Los centros de las celdas de un racimo de `n`, por filas de arriba abajo y de izquierda a
/// derecha, alrededor de su centro de masa, para celdas de `alto` separadas `sep`. El centro de masa
/// y no el de la caja: es adonde lleva el ancla el líquido de su gota, y con el de la caja, en los
/// racimos que no son simétricos (3, 5, 6, 8, 9…), la gota quedaba corrida hasta 0,22 radios de sus
/// hexágonos.
pub fn centros(n: u32, alto: f32, sep: f32) -> Vec<[f32; 2]> {
    let f = forma_colmena(n);
    let ancho = alto * ANCHO;
    let (paso_x, paso_y) = (ancho + sep, alto * 0.75 + sep * ANCHO);
    let mut c = Vec::with_capacity(n as usize);
    for (fila, (largo, inicio)) in f.largos.iter().zip(&f.inicios).enumerate() {
        for j in 0..*largo {
            c.push([(inicio + j as f32) * paso_x, fila as f32 * paso_y]);
        }
    }
    let cuantas = c.len().max(1) as f32;
    let (sx, sy) = c.iter().fold((0.0, 0.0), |(a, b), p| (a + p[0], b + p[1]));
    let medio = [sx / cuantas, sy / cuantas];
    for p in &mut c {
        *p = [p[0] - medio[0], p[1] - medio[1]];
    }
    c
}

/// Ver el puente. El radio de un círculo de la misma área que el racimo, con sus celdas pegadas
/// (cada una ocupa su paso a lo ancho por su paso a lo alto): el de su gota, que tiene su forma.
pub fn radio_racimo(celdas: u32) -> f32 {
    let (paso_x, paso_y) = (
        CELDA.alto * ANCHO + CELDA.separacion,
        CELDA.alto * 0.75 + CELDA.separacion * ANCHO,
    );
    (celdas as f32 * paso_x * paso_y / std::f32::consts::PI).sqrt()
}

/// La media de min(ρ², 1) en la forma del racimo, con ρ en radios de su gota desde su centro de
/// masa: en un disco de radio 1, 0,5. Con ella el arrastre de la gota tira del borde y empuja el
/// núcleo sin mover su centro de masa (`GotaGpu.racimo`); con el 0,5 del disco de nodos, en un
/// racimo el tirón no sumaba cero y corría la gota mientras se arrastraba. Sin celdas, el disco.
pub fn rho2_medio(celdas: u32) -> f32 {
    if celdas == 0 {
        return 0.5;
    }
    // cada celda, pegada a sus vecinas, muestreada en una rejilla de LADO × LADO sobre su caja
    const LADO: usize = 64;
    let unidad = radio_racimo(celdas);
    let apotema = (CELDA.alto * ANCHO + CELDA.separacion) * 0.5 / unidad;
    let punta = apotema / ANCHO;
    let (mut suma, mut cuenta) = (0.0_f64, 0_u64);
    for c in centros(celdas, CELDA.alto, CELDA.separacion) {
        for iy in 0..LADO {
            for ix in 0..LADO {
                let u = [
                    (ix as f32 + 0.5) / LADO as f32 * 2.0 - 1.0,
                    (iy as f32 + 0.5) / LADO as f32 * 2.0 - 1.0,
                ];
                let p = [u[0] * apotema, u[1] * punta];
                // el hexágono con la punta arriba: lados verticales a la apotema, y los inclinados
                if p[0].abs() > apotema || p[0].abs() * 0.5 + p[1].abs() * ANCHO > apotema {
                    continue;
                }
                let x = [c[0] / unidad + p[0], c[1] / unidad + p[1]];
                suma += f64::from((x[0] * x[0] + x[1] * x[1]).min(1.0));
                cuenta += 1;
            }
        }
    }
    (suma / cuenta.max(1) as f64) as f32
}

/// Las formas ya tejidas, por número de celdas: tejer una cuesta, y cada fotograma pide las mismas.
#[derive(Debug, Default)]
pub struct EstadoRacimos {
    formas: HashMap<u32, Vec<[f32; 2]>>,
}

/// Ver el puente.
pub fn estado_racimos() -> Box<EstadoRacimos> {
    Box::default()
}

impl EstadoRacimos {
    /// Ver el puente.
    pub fn rellenar(&mut self, escena: &Escena, nodos: &[Nodo], r: &mut RacimosGpu) -> bool {
        let factor = if escena.factor_radio > 0.0 {
            escena.factor_radio
        } else {
            1.0
        };
        let alto = CELDA.alto * factor;
        r.forma = [alto, alto * ANCHO, CELDA.esquina * factor, 0.0];
        let cuantos = (escena.cuenta_nodos as usize).min(nodos.len()).min(MAX_RACIMOS);
        let mut usadas = 0;
        for (i, n) in nodos[..cuantos].iter().enumerate() {
            // los que tienen gota los pinta ella, deformados con el líquido
            let bien = i >= MAX_GOTAS && n.x.is_finite() && n.y.is_finite();
            let celdas = if bien {
                (n.celdas as usize).min(MAX_CELDAS - usadas)
            } else {
                0
            };
            let forma = self
                .formas
                .entry(n.celdas)
                .or_insert_with(|| centros(n.celdas, CELDA.alto, CELDA.separacion));
            r.racimos[i] = [usadas as u32, celdas as u32, 0, 0];
            r.colores[i] = color_rgba(n.rgba);
            for (k, c) in forma.iter().take(celdas).enumerate() {
                r.celdas[usadas + k] = [n.x + c[0] * factor, n.y + c[1] * factor, i as f32, 0.0];
            }
            usadas += celdas;
        }
        r.cuenta = [usadas as f32, cuantos as f32, 0.0, 0.0];
        usadas > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn celdas_de(f: &Forma) -> u32 {
        f.largos.iter().sum()
    }

    /// Las filas suben de una en una, siguen iguales y bajan de una en una.
    fn es_convexa(f: &Forma) {
        let mut bajando = false;
        for w in f.largos.windows(2) {
            let d = i64::from(w[1]) - i64::from(w[0]);
            assert!(d.abs() <= 1, "de una en una: {:?}", f.largos);
            if d < 0 {
                bajando = true;
            }
            assert!(!(bajando && d > 0), "no vuelve a subir: {:?}", f.largos);
        }
    }

    #[test]
    fn las_formas_de_filas_como_en_cortex() {
        let siete = forma_filas(2, 3, 1, 2);
        assert_eq!(siete.largos, [2, 3, 2]);
        assert_eq!(siete.inicios, [0.0, -0.5, 0.0]);
        assert_eq!(celdas_de(&siete), 7);
        assert_eq!(vecindades(&siete), 12, "el hexágono de 7: 6 radios y 6 del anillo");
        let tira = forma_filas(3, 3, 3, 3);
        assert_eq!(tira.largos, [3, 3, 3]);
        assert_eq!(tira.inicios, [0.0, 0.5, 0.0]);
        assert_eq!(tamano_forma(&tira), (3.5, 3));
    }

    #[test]
    fn la_forma_mas_compacta_como_en_cortex() {
        assert_eq!(forma_colmena(1).largos, [1]);
        assert_eq!(forma_colmena(7).largos, [2, 3, 2]);
        assert_eq!(forma_colmena(19).largos, [3, 4, 5, 4, 3]);
        assert_eq!(forma_colmena(37).largos, [4, 5, 6, 7, 6, 5, 4]);
        for n in 1..=80 {
            let f = forma_colmena(n);
            assert_eq!(celdas_de(&f), n);
            es_convexa(&f);
        }
        assert!(forma_colmena(32).largos.len() <= 8);
        assert!(vecindades(&forma_colmena(32)) >= 74);
    }

    #[test]
    fn el_racimo_va_centrado_en_su_masa_y_sus_celdas_no_se_tocan() {
        for n in [1, 3, 5, 7, 10, 19] {
            let c = centros(n, 24.0, 2.0);
            assert_eq!(c.len(), n as usize);
            // su centro de masa, en el centro del nodo: adonde lleva el ancla el líquido de su gota
            let (sx, sy) = c.iter().fold((0.0, 0.0), |(a, b), p| (a + p[0], b + p[1]));
            assert!(sx.abs() < 1e-3 && sy.abs() < 1e-3, "{n}: centrado en su centro de masa");
            // dos celdas, a un paso al menos: su ancho más la separación
            for (i, a) in c.iter().enumerate() {
                for b in &c[i + 1..] {
                    assert!(
                        (a[0] - b[0]).hypot(a[1] - b[1]) >= 24.0 * ANCHO + 2.0 - 1e-3,
                        "{n}: separadas"
                    );
                }
            }
        }
        let paso = (24.0 * ANCHO + 2.0) * (18.0 + 2.0 * ANCHO);
        assert!(
            (radio_racimo(7) * radio_racimo(7) * std::f32::consts::PI - 7.0 * paso).abs() < 1e-2,
            "su área"
        );
    }

    #[test]
    fn el_rho2_medio_es_el_de_su_forma() {
        assert_eq!(rho2_medio(0), 0.5, "sin celdas, el disco");
        // el hexágono de 7, casi un disco; uno de 2, alargado, más lejos de su centro
        assert!((rho2_medio(7) - 0.5).abs() < 0.03, "{}", rho2_medio(7));
        assert!(rho2_medio(2) > rho2_medio(7), "{} {}", rho2_medio(2), rho2_medio(7));
        for n in 1..=20 {
            let r = rho2_medio(n);
            assert!(r > 0.45 && r < 0.7, "{n}: {r}");
        }
    }

    #[test]
    fn rellena_los_racimos_seguidos() {
        let con_gota = Nodo {
            x: 0.0,
            y: 0.0,
            radio: 30.0,
            rgba: 0xffff_ffff,
            celdas: 4,
        };
        let mut nodos = vec![con_gota; MAX_GOTAS];
        nodos.extend([
            Nodo {
                x: 0.0,
                y: 0.0,
                radio: 30.0,
                rgba: 0xff00_00ff,
                celdas: 5,
            },
            Nodo {
                x: 100.0,
                y: 0.0,
                radio: 20.0,
                rgba: 0x00ff_00ff,
                celdas: 3,
            },
        ]);
        let e = Escena {
            escala: 1.0,
            factor_radio: 1.0,
            cuenta_nodos: nodos.len() as u32,
            ..Escena::default()
        };
        let mut r = RacimosGpu::vacio();
        assert!(EstadoRacimos::default().rellenar(&e, &nodos, &mut r));
        // los que tienen gota no llevan celdas aquí: las pinta su gota
        let (a, b) = (MAX_GOTAS, MAX_GOTAS + 1);
        assert_eq!(r.cuenta, [8.0, nodos.len() as f32, 0.0, 0.0]);
        assert_eq!(r.racimos[0], [0, 0, 0, 0]);
        assert_eq!(r.racimos[a], [0, 5, 0, 0]);
        assert_eq!(r.racimos[b], [5, 3, 0, 0]);
        assert_eq!(r.celdas[5][2], b as f32, "su racimo");
        assert!(r.celdas[5][0] > 50.0, "junto a su nodo");
        assert_eq!(r.colores[b], [0.0, 1.0, 0.0, 1.0]);
    }
}
