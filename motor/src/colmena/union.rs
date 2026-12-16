//! Los racimos se unen como piezas, encajados en la rejilla hexagonal como en el tetris: las celdas
//! de uno en los huecos del otro, cara con cara, con la separación de la colmena entre ellas. Unidos,
//! guardan su posición relativa y se mueven como una pieza. Cada uno conserva su gota y su burbuja.
//!
//! - Dos que no están unidos ni arrastrados y se acercan se atraen, cada vez más deprisa, hasta
//!   encajar, cada sitio de encaje con la misma parte de las direcciones (`repartido`).
//! - Arrastrar un racimo lo saca de su pieza al momento, para recolocarlo: mientras va, salta al
//!   sitio de encaje más cercano al ratón de los racimos que tenga cerca, y lejos de todos va suelto.
//!   Al soltarlo, se une a los que toque encajado.
//! - Arrastrar con Mayús lleva la pieza entera.
//!
//! (Katana, 2026-11-24.) Va antes que el choque (`choque`): la unión acerca y encaja; el choque
//! aparta lo que se solape.

use std::collections::{HashMap, HashSet};

use super::camara::{Bordes, HOLGURA_HUECO, fuera_del_hueco, hueco, vista};
use super::choque::{RechazoPar, fuera_de_envolvente};
use super::puente::{Escena, Nodo};
use super::racimo::{ANCHO, CELDA, centros};

/// Lo que se atraen dos racimos, y lo que tiene que estar de un sitio de encaje el arrastrado para
/// saltar a él (en pasos entre celdas).
pub const ALCANCE: f32 = 1.5;

/// 1/s: lo deprisa que se acercan al encaje dos que se atraen: cada segundo les queda e^-RAPIDEZ de
/// lo que les faltaba, así que aceleran al principio y llegan suaves.
pub const RAPIDEZ: f32 = 12.0;

/// Lo que les falta para encajar (en pasos) por debajo de lo cual encajan del todo y se unen.
pub const ENCAJE: f32 = 0.05;

/// Cada cuánto (en pasos) se mira, por el camino hacia un sitio de encaje, que no se solapen.
const PASO_CAMINO: f32 = 0.2;

/// Una unión: lo que va del nodo `a` al `b` (mundo), fijo desde que encajaron.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Union {
    a: usize,
    b: usize,
    desde_a: [f32; 2],
}

/// La entrada entera de una llamada a `unir`, por bits: la escena (cada campo), el arrastrado,
/// si va con su pieza y los `n` primeros nodos (posición, radio, color y celdas). Se
/// guarda la de una llamada que no movió ningún nodo ni cambió el estado, y si la siguiente
/// llamada trae la misma, su resultado es el mismo: no mover nada. Comparar por `to_bits`,
/// nunca con una tolerancia: un ulp de diferencia es otra entrada.
/// El `dt` no va: solo entra en `atraer` para escalar el movimiento de los pares que ya
/// están en `cerca`, y el primer par de `cerca` pone `movido`; una llamada guardada no movió
/// ningún nodo, así que su `cerca` estaba vacío y otro `dt` —también el de un reloj, que
/// cambia de bits en cada fotograma— daría el mismo resultado: no mover nada.
#[derive(Clone, Debug, PartialEq)]
struct EntradaQuieta {
    escena: [u32; 13],
    arrastrado: u32,
    pieza: bool,
    nodos: Vec<[u32; 5]>,
}

impl EntradaQuieta {
    fn de(escena: &Escena, nodos: &[Nodo], arrastrado: u32, pieza: bool) -> EntradaQuieta {
        EntradaQuieta {
            escena: [
                escena.hueco[0].to_bits(),
                escena.hueco[1].to_bits(),
                escena.hueco[2].to_bits(),
                escena.hueco[3].to_bits(),
                escena.centro_x.to_bits(),
                escena.centro_y.to_bits(),
                escena.escala.to_bits(),
                escena.factor_radio.to_bits(),
                escena.cuenta_nodos,
                escena.resaltado,
                escena.pulsos,
                escena.ancho,
                escena.alto,
            ],
            arrastrado,
            pieza,
            nodos: nodos
                .iter()
                .map(|p| [p.x.to_bits(), p.y.to_bits(), p.radio.to_bits(), p.rgba, p.celdas])
                .collect(),
        }
    }
}

/// El estado que decide lo que hace `unir`, por bits: las uniones, los destinos, las
/// provisionales y lo que se arrastraba. Las formas y la caché de ranuras no van: guardan
/// valores que salen solo de su clave, así que no cambian ningún resultado.
type EstadoQueDecide = (
    Vec<(usize, usize, [u32; 2])>,
    Vec<(usize, usize, [u32; 2])>,
    Vec<(usize, usize, [u32; 2])>,
    Option<(usize, bool)>,
);

/// Las uniones, de un fotograma al siguiente, y lo que se está arrastrando.
#[derive(Debug, Default)]
pub struct UnionRacimos {
    formas: HashMap<u32, Vec<[f32; 2]>>,
    uniones: Vec<Union>,
    /// El sitio al que va cada par que se atrae, desde que empezó a atraerse: sin cambiar de destino
    /// a medio camino.
    destinos: Vec<(usize, usize, [f32; 2])>,
    /// El que se arrastraba en la llamada anterior, y si con su pieza.
    arrastrando: Option<(usize, bool)>,
    /// Las uniones del arrastrado sin Mayús con los racimos a los que está encajado donde lo deja
    /// la unión, adonde lo lleva el choque. Solo para verlas (`piezas_vistas`), no para el choque.
    provisionales: Vec<Union>,
    /// `ranuras` ya calculadas, por los bits de sus `pares` y el paso. La clave es exacta: si las
    /// celdas relativas de una pieza de varios racimos bailan un ulp al moverse (se calculan como
    /// `nodos[k] - nodos[r]` y al cambiar de binada el redondeo cambia), la clave cambia y se
    /// recalcula. El resultado es el mismo; solo se pierde el acierto.
    cache_ranuras: HashMap<Vec<u32>, Vec<[f32; 2]>>,
    /// Peso en bytes de `cache_ranuras` (claves y sitios), para acotarla por bytes.
    cache_ranuras_bytes: usize,
    /// La entrada de la última llamada que no movió ningún nodo ni cambió el estado que
    /// decide; si la siguiente trae la misma, devuelve lo mismo sin recalcular.
    quietud: Option<EntradaQuieta>,
    /// Tope de bytes de la caché solo en pruebas; None, el presupuesto normal.
    #[cfg(test)]
    tope_cache_ranuras: Option<usize>,
}

/// Presupuesto de la caché de ranuras, en bytes: al pasarlo se vacía entera (determinista, y
/// vaciar no cambia ningún resultado, solo recalcula). Una entrada que sola pasa del presupuesto
/// no se guarda.
const PRESUPUESTO_CACHE_RANURAS: usize = 16 * 1024 * 1024;

// Cuántas llamadas se han devuelto desde el reposo guardado; solo para que las pruebas
// comprueben que reutilizar con otro `dt` reutiliza de verdad, y no solo acierta.
#[cfg(test)]
thread_local! {
    static REUTILIZACIONES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Ver el puente.
pub fn union_racimos() -> Box<UnionRacimos> {
    Box::default()
}

/// Los seis vecinos de una celda en la rejilla, a un paso: de 60 en 60 grados desde la horizontal.
fn vecinos(paso: f32) -> [[f32; 2]; 6] {
    let (x, y) = (paso * 0.5, paso * ANCHO);
    [[paso, 0.0], [x, y], [-x, y], [-paso, 0.0], [-x, -y], [x, -y]]
}

/// Mezcla barata y determinista para el conjunto de pares ya vistos de `ranuras`: solo reparte
/// las claves entre cubos; nunca decide nada.
#[derive(Default)]
struct MezclaPares(u64);

impl std::hash::Hasher for MezclaPares {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// Los sitios de encaje de dos racimos: lo que tendría que ir del primero al segundo para que se
/// toquen cara con cara en la rejilla sin solaparse, cada uno una vez, por su ángulo alrededor del
/// primero. `pares`, lo que va de cada celda del segundo a cada una del primero (como en el choque).
fn ranuras(pares: &[[f32; 2]], paso: f32) -> Vec<[f32; 2]> {
    let rechazo = RechazoPar::de(paso);
    let mut r: Vec<[f32; 2]> = Vec::new();
    // Un par repetido bit a bit genera los mismos candidatos que su primera copia, y esos
    // candidatos ya salieron o ya se descartaron con él: se salta sin cambiar el resultado.
    // Solo con valores finitos y con sitio de sobra: con un candidato infinito, la cuenta de
    // lo repetido da NaN y el original lo vuelve a sacar.
    let unicos: Vec<[f32; 2]>;
    let pares: &[[f32; 2]] = if pares.len() >= 64
        && paso.is_finite()
        && paso <= f32::MAX * 0.25
        && (1e-3 * paso) > 0.0
        && pares.iter().all(|q| {
            q[0].is_finite() && q[1].is_finite() && q[0].abs() <= f32::MAX * 0.25 && q[1].abs() <= f32::MAX * 0.25
        }) {
        let mut vistos: HashSet<[u32; 2], std::hash::BuildHasherDefault<MezclaPares>> = HashSet::default();
        let mut u: Vec<[f32; 2]> = Vec::with_capacity(pares.len());
        for q in pares {
            if vistos.insert([q[0].to_bits(), q[1].to_bits()]) {
                u.push(*q);
            }
        }
        unicos = u;
        &unicos
    } else {
        pares
    };
    // Los dos barridos de cada candidato se acotan con rejillas, sin cambiar ningún resultado:
    // un par solo puede caer dentro del hexágono si queda a menos de 1,25 pasos del candidato
    // (su vértice está a 1,1547 pasos), y un sitio ya salido solo puede repetirlo si queda a
    // menos de 1e-3 pasos. La rejilla solo elige a quién se le aplica la misma prueba de
    // siempre; fuera de su alcance se barre todo, como antes.
    let celda_pares = 1.25 * paso as f64;
    // Rejilla densa sobre la caja de los pares, con las cabezas de cada celda y el siguiente
    // de cada par: sin mezcla, solo índices.
    let (mut cabezas, mut siguientes, mut nx, mut origen) = (Vec::new(), Vec::new(), 0i64, [0.0f64; 2]);
    let con_rejilla = paso > 0.0 && pares.len() >= 64 && pares.iter().all(|x| x[0].is_finite() && x[1].is_finite());
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    if con_rejilla {
        for x in pares {
            x0 = x0.min(x[0] as f64);
            y0 = y0.min(x[1] as f64);
            x1 = x1.max(x[0] as f64);
            y1 = y1.max(x[1] as f64);
        }
        let ancho = ((x1 - x0) / celda_pares).ceil().min(1.0e9) as i64 + 3;
        let alto = ((y1 - y0) / celda_pares).ceil().min(1.0e9) as i64 + 3;
        // solo si la caja cabe en memoria y no es enorme para los pares que hay: con pocos
        // pares muy separados, reservarla y rellenarla costaría más que barrerlos todos.
        if (1..=8192).contains(&ancho)
            && (1..=8192).contains(&alto)
            && ancho * alto <= 1 << 22
            && ancho * alto <= (pares.len() as i64).saturating_mul(pares.len() as i64)
        {
            nx = ancho;
            origen = [x0, y0];
            cabezas = vec![u32::MAX; (ancho * alto) as usize];
            siguientes = vec![u32::MAX; pares.len()];
            for (i, x) in pares.iter().enumerate() {
                let c = (
                    ((x[0] as f64 - origen[0]) / celda_pares).floor() as i64,
                    ((x[1] as f64 - origen[1]) / celda_pares).floor() as i64,
                );
                let k = ((c.1 + 1) * nx + c.0 + 1) as usize;
                siguientes[i] = cabezas[k];
                cabezas[k] = i as u32;
            }
        }
    }
    let con_rejilla = !cabezas.is_empty();
    let eps = 1e-3 * paso;
    // Rejilla densa de los sitios ya salidos, con celdas de un cuarto de paso sobre la misma
    // caja (con un paso más por cada lado, lo que se apartan los candidatos): un sitio solo
    // puede repetir a otro si queda en su celda o en las de al lado.
    let (mut cabezas_v, mut siguientes_v, mut nx_v, mut ny_v, mut origen_v) =
        (Vec::new(), Vec::new(), 0i64, 0i64, [0.0f64; 2]);
    if con_rejilla {
        let celda_v = 0.25 * paso as f64;
        let ancho_v = ((x1 - x0 + 2.0 * paso as f64) / celda_v).ceil() as i64 + 1;
        let alto_v = ((y1 - y0 + 2.0 * paso as f64) / celda_v).ceil() as i64 + 1;
        if (1..=8192).contains(&ancho_v)
            && (1..=8192).contains(&alto_v)
            && ancho_v * alto_v <= 1 << 22
            && ancho_v * alto_v <= (pares.len() as i64).saturating_mul(pares.len() as i64)
        {
            nx_v = ancho_v;
            ny_v = alto_v;
            origen_v = [x0 - paso as f64, y0 - paso as f64];
            cabezas_v = vec![u32::MAX; (ancho_v * alto_v) as usize];
        }
    }
    let con_vistos = !cabezas_v.is_empty();
    let celda_v = 0.25 * paso as f64;
    for q in pares {
        for v in vecinos(paso) {
            let e = [q[0] + v[0], q[1] + v[1]];
            let celda_e_v = (
                (((e[0] as f64 - origen_v[0]) / celda_v).floor() as i64).clamp(0, (nx_v - 1).max(0)),
                (((e[1] as f64 - origen_v[1]) / celda_v).floor() as i64).clamp(0, (ny_v - 1).max(0)),
            );
            let repetido = if con_vistos && eps > 0.0 {
                (-1..=1).any(|i| {
                    (-1..=1).any(|j| {
                        let k = (celda_e_v.1 + j) * nx_v + celda_e_v.0 + i;
                        if k < 0 || k as usize >= cabezas_v.len() {
                            return false;
                        }
                        let mut x = cabezas_v[k as usize];
                        let mut vale = false;
                        while x != u32::MAX && !vale {
                            let s = r[x as usize];
                            vale = (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < eps;
                            x = siguientes_v[x as usize];
                        }
                        vale
                    })
                })
            } else {
                r.iter().any(|s| (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < eps)
            };
            if repetido {
                continue;
            }
            let dentro = if con_rejilla {
                let c = (
                    (((e[0] as f64 - origen[0]) / celda_pares).floor() as i64).clamp(-2, 8194),
                    (((e[1] as f64 - origen[1]) / celda_pares).floor() as i64).clamp(-2, 8194),
                );
                (-1..=1).any(|i| {
                    (-1..=1).any(|j| {
                        let k = (c.1 + 1 + j) * nx + c.0 + 1 + i;
                        if k < 0 || k as usize >= cabezas.len() {
                            return false;
                        }
                        let mut x = cabezas[k as usize];
                        let mut vale = false;
                        while x != u32::MAX && !vale {
                            let p = pares[x as usize];
                            vale = rechazo.dentro([e[0] - p[0], e[1] - p[1]]);
                            x = siguientes[x as usize];
                        }
                        vale
                    })
                })
            } else {
                pares.iter().any(|x| rechazo.dentro([e[0] - x[0], e[1] - x[1]]))
            };
            if dentro {
                continue;
            }
            if con_vistos {
                let k = (celda_e_v.1 * nx_v + celda_e_v.0) as usize;
                if k < cabezas_v.len() {
                    siguientes_v.push(cabezas_v[k]);
                    cabezas_v[k] = r.len() as u32;
                } else {
                    siguientes_v.push(u32::MAX);
                }
            }
            r.push(e);
        }
    }
    r.sort_by(|a, b| a[1].atan2(a[0]).total_cmp(&b[1].atan2(b[0])));
    r
}

/// El sitio de encaje para un racimo que llega por `p`, con todos los sitios a partes iguales: cada
/// uno, la misma porción de direcciones (una vuelta entre los que hay), en su orden alrededor, con
/// el peine de porciones girado para caer lo más cerca de sus sitios. El más cercano favorecía las
/// esquinas: allí los sitios están más separados y cada uno recogía más direcciones (35° frente a
/// 15° con un racimo de 7 y uno de 3), y por eso se unían más por ellas (Katana, 2026-11-24).
fn repartido(p: [f32; 2], ranuras: &[[f32; 2]]) -> Option<[f32; 2]> {
    let n = ranuras.len();
    if n == 0 {
        return None;
    }
    let ancho = std::f32::consts::TAU / n as f32;
    // el giro del peine: la media circular de lo que se aparta cada sitio de su porción
    let (s, c) = ranuras.iter().enumerate().fold((0.0, 0.0), |(s, c), (k, e)| {
        let a = e[1].atan2(e[0]) - k as f32 * ancho;
        (s + a.sin(), c + a.cos())
    });
    let giro = s.atan2(c);
    let llega = (p[1].atan2(p[0]) - giro).rem_euclid(std::f32::consts::TAU);
    Some(ranuras[((llega / ancho).round() as usize) % n])
}

/// Los grupos de racimos unidos: el de cada nodo, un número por pieza.
fn piezas(n: usize, uniones: &[Union]) -> Vec<usize> {
    let mut pieza: Vec<usize> = (0..n).collect();
    let raiz = |pieza: &Vec<usize>, mut k: usize| {
        while pieza[k] != k {
            k = pieza[k];
        }
        k
    };
    for u in uniones {
        if u.a >= n || u.b >= n {
            continue;
        }
        let (ra, rb) = (raiz(&pieza, u.a), raiz(&pieza, u.b));
        if ra != rb {
            pieza[ra.max(rb)] = ra.min(rb);
        }
    }
    (0..n).map(|k| raiz(&pieza, k)).collect()
}

/// Lo que va de cada celda del segundo racimo a cada una del primero: con lo que va del primero al
/// segundo dentro del hexágono de alguno, ese par de celdas se solapa (como en el choque).
fn pares(primero: &[[f32; 2]], segundo: &[[f32; 2]]) -> Vec<[f32; 2]> {
    primero
        .iter()
        .flat_map(|a| segundo.iter().map(move |b| [a[0] - b[0], a[1] - b[1]]))
        .collect()
}

/// Lleva la pieza del racimo `k` entera dentro de la vista `v` (mundo), con todas las celdas de sus
/// racimos, y fuera del hueco `h`; si no cabe, centrada. Quien integra solo frena al racimo que lleva el cursor, y el resto
/// de su pieza salía de la vista: su gota, con el centro fuera, se aplastaba contra el borde y
/// costaba el doble en la GPU (0,87 ms frente a 0,43), y la pieza empujaba a otras contra el borde
/// hasta solaparlas. Devuelve si la movió.
fn dentro_de_la_vista(
    nodos: &mut [Nodo],
    celdas: &[Option<Vec<[f32; 2]>>],
    pieza: &[usize],
    k: usize,
    v: [f32; 4],
    h: Option<[f32; 4]>,
    factor: f32,
) -> bool {
    let medio = CELDA.alto * 0.5 * factor;
    let (mut x0, mut y0, mut x1, mut y1) = (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
    for (m, p) in nodos.iter().enumerate() {
        let Some(cm) = celdas[m].as_ref().filter(|_| pieza[m] == pieza[k]) else {
            continue;
        };
        for c in cm {
            x0 = x0.min(p.x + c[0] - medio);
            y0 = y0.min(p.y + c[1] - medio);
            x1 = x1.max(p.x + c[0] + medio);
            y1 = y1.max(p.y + c[1] + medio);
        }
    }
    if !x0.is_finite() {
        return false;
    }
    // lo que hay que moverla en cada eje: hasta dentro, o, si no cabe, hasta el centro
    let mover = |desde: f32, hasta: f32, v0: f32, v1: f32| {
        if hasta - desde > v1 - v0 {
            (v0 + v1 - desde - hasta) * 0.5
        } else if desde < v0 {
            v0 - desde
        } else if hasta > v1 {
            v1 - hasta
        } else {
            0.0
        }
    };
    let (mut mx, mut my) = (mover(x0, x1, v[0], v[2]), mover(y0, y1, v[1], v[3]));
    // fuera del hueco, celda a celda: una pieza en L alrededor de su esquina no entra en él
    if let Some(h) = h {
        let cajas: Vec<[f32; 4]> = nodos
            .iter()
            .enumerate()
            .filter(|(m, _)| pieza[*m] == pieza[k])
            .filter_map(|(m, p)| celdas[m].as_ref().map(|cm| (p, cm)))
            .flat_map(|(p, cm)| cm.iter().map(move |c| (p.x + c[0] + mx, p.y + c[1] + my)))
            .map(|(x, y)| [x - medio, y - medio, x + medio, y + medio])
            .collect();
        let m = fuera_del_hueco(&cajas, v, h, |_| false);
        (mx, my) = (mx + m[0], my + m[1]);
    }
    if mx == 0.0 && my == 0.0 {
        return false;
    }
    for (m, p) in nodos.iter_mut().enumerate() {
        if pieza[m] == pieza[k] {
            p.x += mx;
            p.y += my;
        }
    }
    true
}
/// Si el racimo `k` en `en` se solapa con algún otro.
fn solapa(nodos: &[Nodo], celdas: &[Option<Vec<[f32; 2]>>], k: usize, en: [f32; 2], paso: f32) -> bool {
    let Some(ck) = &celdas[k] else {
        return false;
    };
    let radio_k = ck.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max);
    let rechazo = RechazoPar::de(paso);
    (0..nodos.len()).any(|o| {
        let Some(co) = celdas.get(o).and_then(Option::as_ref).filter(|_| o != k) else {
            return false;
        };
        let p = [en[0] - nodos[o].x, en[1] - nodos[o].y];
        let radio_o = co.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max);
        if fuera_de_envolvente(p, radio_k, radio_o, paso) {
            return false;
        }
        pares(co, ck).iter().any(|q| rechazo.dentro([p[0] - q[0], p[1] - q[1]]))
    })
}

/// A qué distancia del centro de una pieza puede estar el de un racimo ajeno para que haya
/// que mirarlo al comprobar los sitios de encaje: cada pieza se mueve como mucho la mitad de
/// lo que le falta para encajar, así que un ajeno más lejos que esto queda, en todo el
/// camino, fuera de la envolvente con la que se le descartaría paso a paso (la misma cuenta
/// de `fuera_de_envolvente`, con un poco más de margen que su 1,25 por el redondeo).
fn umbral_ajeno(radio_cs: f32, radio_o: f32, paso: f32, max_falta: f32) -> f32 {
    radio_cs + radio_o + paso * 1.35 + max_falta * 0.5
}

impl UnionRacimos {
    /// Solo en pruebas: baja el presupuesto de la caché para forzar su vaciado.
    #[cfg(test)]
    pub(crate) fn limitar_cache_ranuras(&mut self, bytes: usize) {
        self.tope_cache_ranuras = Some(bytes);
    }

    /// El estado que decide, por bits, para mirar si una llamada lo dejó como estaba.
    fn estado_que_decide(&self) -> EstadoQueDecide {
        let bits = |u: &[Union]| -> Vec<(usize, usize, [u32; 2])> {
            u.iter()
                .map(|u| (u.a, u.b, [u.desde_a[0].to_bits(), u.desde_a[1].to_bits()]))
                .collect()
        };
        (
            bits(&self.uniones),
            self.destinos
                .iter()
                .map(|d| (d.0, d.1, [d.2[0].to_bits(), d.2[1].to_bits()]))
                .collect(),
            bits(&self.provisionales),
            self.arrastrando,
        )
    }

    /// `ranuras` de unos `pares`, de la caché si ya se calcularon con el mismo paso: el resultado
    /// es el mismo valor, calculado una sola vez.
    fn ranuras_de(&mut self, pares: &[[f32; 2]], paso: f32) -> Vec<[f32; 2]> {
        let mut clave = Vec::with_capacity(pares.len() * 2 + 1);
        clave.push(paso.to_bits());
        for q in pares {
            clave.push(q[0].to_bits());
            clave.push(q[1].to_bits());
        }
        if let Some(r) = self.cache_ranuras.get(&clave) {
            return r.clone();
        }
        let r = ranuras(pares, paso);
        #[cfg(test)]
        let presupuesto = self.tope_cache_ranuras.unwrap_or(PRESUPUESTO_CACHE_RANURAS);
        #[cfg(not(test))]
        let presupuesto = PRESUPUESTO_CACHE_RANURAS;
        let peso = clave.len() * std::mem::size_of::<u32>() + r.len() * std::mem::size_of::<[f32; 2]>();
        if peso > presupuesto {
            return r;
        }
        if self.cache_ranuras_bytes + peso > presupuesto {
            self.cache_ranuras.clear();
            self.cache_ranuras_bytes = 0;
        }
        self.cache_ranuras_bytes += peso;
        self.cache_ranuras.insert(clave, r.clone());
        r
    }

    /// Las uniones que tendría `k` si se soltara ahora: con cada racimo que toque encajado. Las
    /// ranuras salen de la misma caché que las de `atraer`: son el mismo valor.
    fn encajes_de(&mut self, nodos: &[Nodo], celdas: &[Option<Vec<[f32; 2]>>], k: usize, paso: f32) -> Vec<Union> {
        let Some(ck) = &celdas[k] else {
            return Vec::new();
        };
        let mut uniones = Vec::new();
        for (o, co) in celdas.iter().enumerate() {
            let Some(co) = co.as_ref().filter(|_| o != k) else {
                continue;
            };
            let p = [nodos[k].x - nodos[o].x, nodos[k].y - nodos[o].y];
            let encajado = self
                .ranuras_de(&pares(co, ck), paso)
                .iter()
                .any(|e| (e[0] - p[0]).hypot(e[1] - p[1]) < ENCAJE * paso);
            if encajado {
                uniones.push(Union { a: o, b: k, desde_a: p });
            }
        }
        uniones
    }

    /// Ver el puente. La pieza de cada uno de los `n` primeros racimos: el número de su primer racimo.
    pub fn piezas(&self, n: u32) -> Vec<u32> {
        piezas(n as usize, &self.uniones)
            .into_iter()
            .map(|p| p as u32)
            .collect()
    }
    /// Ver el puente. Las piezas como se ven: las de `piezas`, con el arrastrado sin Mayús ya en la
    /// pieza a la que está encajado, las uniones que tendrá al soltarlo. Sin esto, mientras se
    /// arrastraba seguía siendo una pieza aparte y el líquido le dibujaba su propio canal junto al de
    /// la pieza (Katana, 2026-11-25). Encajado donde lo deja la unión o donde está en `nodos`, tras el
    /// choque, que lo lleva de lo uno a lo otro poco a poco: solo con lo primero, se veía fuera de su
    /// pieza estando aún encajado en ella, y los canales de las dos cambiaban de camino de golpe; solo
    /// con lo segundo, al pasar de un encaje a otro de la misma pieza se veía fuera unos fotogramas
    /// (Katana, 2026-12-15).
    pub fn piezas_vistas(&mut self, escena: &Escena, nodos: &[Nodo]) -> Vec<u32> {
        let n = (escena.cuenta_nodos as usize).min(nodos.len());
        let nodos = &nodos[..n];
        let mut uniones: Vec<Union> = self
            .uniones
            .iter()
            .chain(&self.provisionales)
            .filter(|u| u.a < n && u.b < n)
            .copied()
            .collect();
        if let Some((k, false)) = self.arrastrando
            && k < n
        {
            let factor = if escena.factor_radio > 0.0 {
                escena.factor_radio
            } else {
                1.0
            };
            let paso = (CELDA.alto * ANCHO + CELDA.separacion) * factor;
            let celdas = self.celdas(nodos, factor);
            uniones.extend(self.encajes_de(nodos, &celdas, k, paso));
        }
        piezas(n, &uniones).into_iter().map(|p| p as u32).collect()
    }

    /// Las celdas de cada nodo, alrededor de él (sin su posición); None, sin celdas o sin sitio.
    fn celdas(&mut self, nodos: &[Nodo], factor: f32) -> Vec<Option<Vec<[f32; 2]>>> {
        nodos
            .iter()
            .map(|p| {
                (p.celdas > 0 && p.x.is_finite() && p.y.is_finite()).then(|| {
                    self.formas
                        .entry(p.celdas)
                        .or_insert_with(|| centros(p.celdas, CELDA.alto, CELDA.separacion))
                        .iter()
                        .map(|c| [c[0] * factor, c[1] * factor])
                        .collect()
                })
            })
            .collect()
    }
    /// Ver el puente. Lleva la pieza del arrastrado o recoloca el arrastrado, une al soltar, atrae
    /// y encaja los demás, tras `dt` segundos. `arrastrado`: el índice + 1 del que lleva el cursor
    /// (0, ninguno); `pieza`, si se arrastra con su pieza (Mayús). Los nodos sin celdas no se unen.
    /// Devuelve si movió alguno.
    pub fn unir(&mut self, escena: &Escena, nodos: &mut [Nodo], arrastrado: u32, pieza: bool, dt: f32) -> bool {
        let n = (escena.cuenta_nodos as usize).min(nodos.len());
        // Si la llamada anterior trajo esta misma entrada y no movió ningún nodo ni cambió
        // el estado que decide, esta trae el mismo resultado: no mover nada. El estado con el
        // que entra es el que aquella dejó, porque entre llamadas solo `piezas_vistas` toca
        // las formas y la caché, que no deciden nada.
        let entrada = EntradaQuieta::de(escena, &nodos[..n], arrastrado, pieza);
        if self.quietud.as_ref() == Some(&entrada) {
            #[cfg(test)]
            REUTILIZACIONES.with(|r| r.set(r.get() + 1));
            return false;
        }
        let estado_antes = self.estado_que_decide();
        let nodos_antes: Vec<[u32; 2]> = nodos[..n].iter().map(|p| [p.x.to_bits(), p.y.to_bits()]).collect();
        let nodos = &mut nodos[..n];
        let factor = if escena.factor_radio > 0.0 {
            escena.factor_radio
        } else {
            1.0
        };
        let dt = if dt.is_finite() { dt.clamp(0.0, 0.1) } else { 0.0 };
        let arrastrado = (arrastrado as usize).checked_sub(1).filter(|&k| k < n);
        let paso = (CELDA.alto * ANCHO + CELDA.separacion) * factor;
        self.uniones.retain(|u| u.a < n && u.b < n);
        self.destinos.retain(|&(a, b, _)| a < n && b < n);
        let celdas = self.celdas(nodos, factor);
        // al empezar a arrastrar uno sin Mayús, sale de su pieza
        let ahora = arrastrado.map(|k| (k, pieza));
        if let Some((k, false)) = ahora
            && self.arrastrando != ahora
        {
            self.uniones.retain(|u| u.a != k && u.b != k);
        }
        // al soltarlo, se une a los que toque encajado
        if let (Some((k, false)), None) = (self.arrastrando, ahora)
            && k < n
        {
            self.unir_al_soltar(nodos, &celdas, k, paso);
        }
        self.arrastrando = ahora;
        let mut movido = self.seguir(nodos, arrastrado);
        if let Some((k, false)) = ahora {
            movido |= self.recolocar(nodos, &celdas, k, paso);
        }
        // la pieza del arrastrado, entera dentro de la vista
        if let (Some(k), Some(v)) = (arrastrado, vista(escena)) {
            movido |= dentro_de_la_vista(nodos, &celdas, &piezas(n, &self.uniones), k, v, hueco(escena), factor);
        }
        movido |= self.atraer(nodos, &celdas, arrastrado, paso, Bordes::de(escena), dt);
        // a lo que está encajado el arrastrado, tras moverse todo
        self.provisionales = match ahora {
            Some((k, false)) => self.encajes_de(nodos, &celdas, k, paso),
            _ => Vec::new(),
        };
        // Si no se movió ningún nodo (bit a bit) ni cambió el estado que decide, la entrada
        // queda guardada para la siguiente llamada; si no, no vale ninguna.
        let nodos_igual = nodos_antes
            .iter()
            .zip(nodos.iter())
            .all(|(antes, p)| antes[0] == p.x.to_bits() && antes[1] == p.y.to_bits());
        self.quietud = if !movido && nodos_igual && estado_antes == self.estado_que_decide() {
            Some(entrada)
        } else {
            None
        };
        movido
    }

    /// Pone a cada racimo de una pieza en su sitio exacto en ella: desde el arrastrado (o, si nadie
    /// la arrastra, desde su primer racimo), de unión en unión, cada vecino a lo que guarda su unión.
    /// Una pieza es un cuerpo rígido. Antes se corregía cada unión a medias unas vueltas, y con el
    /// ratón deprisa no llegaba: arrastrando una pieza de seis, un racimo se apartaba hasta 4,4 pasos
    /// de su sitio y se montaba sobre los suyos, que entre sí no chocan.
    fn seguir(&mut self, nodos: &mut [Nodo], arrastrado: Option<usize>) -> bool {
        let n = nodos.len();
        let pieza = piezas(n, &self.uniones);
        let mut puesto = vec![false; n];
        let mut movido = false;
        // las raíces: el arrastrado primero, y luego el primero de cada pieza que quede
        let raices = arrastrado.into_iter().chain(0..n);
        for raiz in raices {
            if puesto[raiz] {
                continue;
            }
            puesto[raiz] = true;
            let mut cola = vec![raiz];
            while let Some(a) = cola.pop() {
                for u in &self.uniones {
                    let (de, a_otro, signo) = if u.a == a {
                        (u.a, u.b, 1.0)
                    } else if u.b == a {
                        (u.b, u.a, -1.0)
                    } else {
                        continue;
                    };
                    if puesto[a_otro] || pieza[a_otro] != pieza[de] {
                        continue;
                    }
                    let sitio = [nodos[de].x + u.desde_a[0] * signo, nodos[de].y + u.desde_a[1] * signo];
                    movido |= (nodos[a_otro].x - sitio[0]).abs() + (nodos[a_otro].y - sitio[1]).abs() > 1e-4;
                    (nodos[a_otro].x, nodos[a_otro].y) = (sitio[0], sitio[1]);
                    puesto[a_otro] = true;
                    cola.push(a_otro);
                }
            }
        }
        movido
    }

    /// El arrastrado, donde lo deja el ratón (en `nodos`), salta al sitio de encaje más cercano de
    /// los racimos que tenga a menos del alcance, sin solaparse con ninguno; lejos de todos, se queda
    /// donde lo deja el ratón. Devuelve si saltó.
    fn recolocar(&mut self, nodos: &mut [Nodo], celdas: &[Option<Vec<[f32; 2]>>], k: usize, paso: f32) -> bool {
        let Some(ck) = &celdas[k] else {
            return false;
        };
        let raton = [nodos[k].x, nodos[k].y];
        let radio_k = ck.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max);
        let mut mejor: Option<([f32; 2], f32)> = None;
        for (o, co) in celdas.iter().enumerate() {
            let Some(co) = co.as_ref().filter(|_| o != k) else {
                continue;
            };
            let p = [raton[0] - nodos[o].x, raton[1] - nodos[o].y];
            // rechazo envolvente (bit a bit igual): todo sitio de este racimo queda a radio del
            // otro más el del arrastrado más un paso de su centro, así que si el ratón queda más
            // lejos que eso más el alcance (con holgura), ningún sitio puede valer
            let radio_o = co.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max);
            if p[0].hypot(p[1]) > radio_o + radio_k + paso * (1.0 + ALCANCE) * 1.01 {
                continue;
            }
            for e in self.ranuras_de(&pares(co, ck), paso) {
                let lejos = (e[0] - p[0]).hypot(e[1] - p[1]);
                if lejos >= ALCANCE * paso || mejor.is_some_and(|(_, m)| lejos >= m) {
                    continue;
                }
                let en = [nodos[o].x + e[0], nodos[o].y + e[1]];
                if !solapa(nodos, celdas, k, en, paso) {
                    mejor = Some((en, lejos));
                }
            }
        }
        let Some((en, _)) = mejor else {
            return false;
        };
        (nodos[k].x, nodos[k].y) = (en[0], en[1]);
        true
    }

    /// El que se soltó, a los que toque encajado: unido a cada uno.
    fn unir_al_soltar(&mut self, nodos: &[Nodo], celdas: &[Option<Vec<[f32; 2]>>], k: usize, paso: f32) {
        let nuevas = self.encajes_de(nodos, celdas, k, paso);
        self.uniones.extend(nuevas);
    }

    /// Acerca las piezas que no están unidas ni arrastradas a su sitio de encaje (`repartido`) y, al
    /// llegar, las une: primero el par que esté más cerca de encajar, y cada pieza con una sola a la
    /// vez. Por piezas, no por racimos: cada pieza es un cuerpo, la unión de las celdas de sus
    /// racimos, y sus sitios de encaje son los de las dos piezas enteras, y solo los que, movidas,
    /// no se solapan con nada. Por pares de racimos, dos pares de las mismas piezas tenían destinos
    /// distintos y la pieza iba de uno a otro sin llegar, y un sitio bueno para el par podía montar
    /// otro racimo de la pieza sobre algo, que el choque apartaba: temblaban y se iban de lado.
    fn atraer(
        &mut self,
        nodos: &mut [Nodo],
        celdas: &[Option<Vec<[f32; 2]>>],
        arrastrado: Option<usize>,
        paso: f32,
        bordes: Bordes,
        dt: f32,
    ) -> bool {
        let (v, h) = (bordes.vista, bordes.hueco);
        let n = nodos.len();
        let pieza = piezas(n, &self.uniones);
        // cada pieza con celdas, por su primer racimo: sus racimos y sus celdas, desde ese primero
        let mut cuerpos: Vec<(usize, Vec<usize>, Vec<[f32; 2]>)> = Vec::new();
        for r in 0..n {
            if pieza[r] != r || celdas[r].is_none() || arrastrado.is_some_and(|a| pieza[a] == r) {
                continue;
            }
            let miembros: Vec<usize> = (0..n).filter(|&k| pieza[k] == r && celdas[k].is_some()).collect();
            let todas = miembros
                .iter()
                .flat_map(|&k| {
                    let d = [nodos[k].x - nodos[r].x, nodos[k].y - nodos[r].y];
                    celdas[k].iter().flatten().map(move |c| [d[0] + c[0], d[1] + c[1]])
                })
                .collect();
            cuerpos.push((r, miembros, todas));
        }
        // si las celdas `cs`, puestas desde `en`, caben enteras en la vista y fuera del hueco : un
        // encaje que deja una pieza fuera no vale (el choque la volvería a meter, contra la atracción)
        let medio = CELDA.alto * 0.5 * paso / (CELDA.alto * ANCHO + CELDA.separacion);
        let en_la_vista = |cs: &[[f32; 2]], en: [f32; 2]| {
            v.is_none_or(|v| {
                cs.iter().all(|c| {
                    let (x, y) = (en[0] + c[0], en[1] + c[1]);
                    x - medio >= v[0] && x + medio <= v[2] && y - medio >= v[1] && y + medio <= v[3]
                })
            }) && h.is_none_or(|h| {
                cs.iter().all(|c| {
                    let (x, y) = (en[0] + c[0], en[1] + c[1]);
                    x + medio <= h[0] + HOLGURA_HUECO
                        || x - medio >= h[2] - HOLGURA_HUECO
                        || y + medio <= h[1] + HOLGURA_HUECO
                        || y - medio >= h[3] - HOLGURA_HUECO
                })
            })
        };
        // el radio de cada racimo (lo más lejos que llega una de sus celdas), una sola vez
        let radios: Vec<f32> = celdas
            .iter()
            .map(|c| {
                c.as_ref()
                    .map_or(0.0, |cs| cs.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max))
            })
            .collect();
        let claves: Vec<(usize, usize)> = cuerpos
            .iter()
            .enumerate()
            .flat_map(|(x, a)| cuerpos[x + 1..].iter().map(move |b| (a.0, b.0)))
            .collect();
        self.destinos.retain(|d| claves.contains(&(d.0, d.1)));
        // los candidatos: cada par de piezas, con lo que le falta para encajar
        let mut cerca: Vec<(f32, usize, usize, [f32; 2])> = Vec::new();
        for (x, (ra, ma, ca)) in cuerpos.iter().enumerate() {
            for (rb, mb, cb) in &cuerpos[x + 1..] {
                let p = [nodos[*rb].x - nodos[*ra].x, nodos[*rb].y - nodos[*ra].y];
                let radio = |c: &[[f32; 2]]| c.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max);
                let radio_cuerpo_a = radio(ca);
                let radio_cuerpo_b = radio(cb);
                let lejos = (radio_cuerpo_a + CELDA.alto) + (radio_cuerpo_b + CELDA.alto) + ALCANCE * paso;
                if p[0] * p[0] + p[1] * p[1] > lejos * lejos {
                    self.destinos.retain(|d| (d.0, d.1) != (*ra, *rb));
                    continue;
                }
                let entre = pares(ca, cb);
                // sin sitio al alcance, el par se descarta igual con los sitios ya filtrados
                // (son un subconjunto): saltar la comprobación del camino no cambia el resultado
                let brutos = self.ranuras_de(&entre, paso);
                if brutos
                    .iter()
                    .map(|e| (e[0] - p[0]).hypot(e[1] - p[1]))
                    .reduce(f32::min)
                    .is_none_or(|c| c >= ALCANCE * paso)
                {
                    self.destinos.retain(|d| (d.0, d.1) != (*ra, *rb));
                    continue;
                }
                // si las celdas `cs`, puestas desde `en`, se solapan con algún racimo que no sea
                // de las dos piezas. Rechazo envolvente (bit a bit igual, ver
                // `fuera_de_envolvente`): saltar esos pares no cambia el resultado. La lista de
                // ajenos se hace una vez por pareja: buscar cada racimo en `juntas` en cada paso
                // del camino costaba más que la propia comprobación.
                let rechazo = RechazoPar::de(paso);
                let juntas: Vec<usize> = ma.iter().chain(mb).copied().collect();
                let ajenos: Vec<usize> = (0..n).filter(|o| !juntas.contains(o)).collect();
                // Los ajenos que ni en el paso más cercano del camino pueden tocar a cada pieza:
                // su centro queda, en todo el camino, fuera de la envolvente con la que
                // `solapa_con_otros` los descarta (la misma cuenta, con un poco más de margen),
                // así que mirarlos en cada paso daría siempre que no.
                let max_falta = brutos
                    .iter()
                    .map(|e| (e[0] - p[0]).hypot(e[1] - p[1]))
                    .fold(0.0, f32::max);
                let cerca_de = |base: usize, radio_cs: f32| -> Vec<usize> {
                    ajenos
                        .iter()
                        .copied()
                        .filter(|&o| {
                            if celdas[o].is_none() {
                                return false;
                            }
                            let d = [nodos[o].x - nodos[base].x, nodos[o].y - nodos[base].y];
                            let umbral = umbral_ajeno(radio_cs, radios[o], paso, max_falta);
                            d[0] * d[0] + d[1] * d[1] <= umbral * umbral
                        })
                        .collect()
                };
                let cerca_a = cerca_de(*ra, radio_cuerpo_a);
                let cerca_b = cerca_de(*rb, radio_cuerpo_b);
                let solapa_con_otros = |cs: &[[f32; 2]], radio_cs: f32, en: [f32; 2], cerca: &[usize]| {
                    cerca.iter().any(|&o| {
                        let Some(co) = celdas[o].as_ref() else {
                            return false;
                        };
                        let lejos = [en[0] - nodos[o].x, en[1] - nodos[o].y];
                        if fuera_de_envolvente(lejos, radio_cs, radios[o], paso) {
                            return false;
                        }
                        cs.iter().any(|c| {
                            let dc = [en[0] + c[0] - nodos[o].x, en[1] + c[1] - nodos[o].y];
                            if fuera_de_envolvente(dc, 0.0, radios[o], paso) {
                                return false;
                            }
                            co.iter().any(|q| rechazo.dentro([dc[0] - q[0], dc[1] - q[1]]))
                        })
                    })
                };
                // los sitios de encaje a los que las dos piezas llegan en línea recta, cada una la
                // mitad, sin solaparse por el camino ni entre ellas ni con nada más : un sitio detrás
                // de una esquina obligaba a atravesar al otro, la atracción empujaba hacia dentro y el
                // choque hacia fuera, y no llegaban nunca
                let sitios: Vec<[f32; 2]> = brutos
                    .into_iter()
                    .filter(|e| {
                        let falta = [e[0] - p[0], e[1] - p[1]];
                        let tramos = (falta[0].hypot(falta[1]) / (PASO_CAMINO * paso)).ceil().max(1.0) as usize;
                        (1..=tramos).all(|t| {
                            let s = t as f32 / tramos as f32;
                            let q = [p[0] + falta[0] * s, p[1] + falta[1] * s];
                            let mitad = [falta[0] * s * 0.5, falta[1] * s * 0.5];
                            let en_a = [nodos[*ra].x - mitad[0], nodos[*ra].y - mitad[1]];
                            let en_b = [nodos[*rb].x + mitad[0], nodos[*rb].y + mitad[1]];
                            let choca = t < tramos && entre.iter().any(|r| rechazo.dentro([q[0] - r[0], q[1] - r[1]]));
                            let llega = t == tramos;
                            !choca
                                && !solapa_con_otros(ca, radio_cuerpo_a, en_a, &cerca_a)
                                && !solapa_con_otros(cb, radio_cuerpo_b, en_b, &cerca_b)
                                && (!llega || (en_la_vista(ca, en_a) && en_la_vista(cb, en_b)))
                        })
                    })
                    .collect();
                // el alcance, desde el sitio más cercano: el mismo por todos lados
                let cercano = sitios.iter().map(|e| (e[0] - p[0]).hypot(e[1] - p[1])).reduce(f32::min);
                let Some(cercano) = cercano.filter(|&c| c < ALCANCE * paso) else {
                    self.destinos.retain(|d| (d.0, d.1) != (*ra, *rb));
                    continue;
                };
                // el sitio, repartido por igual, y el mismo hasta encajar mientras siga valiendo
                let fijado = self
                    .destinos
                    .iter()
                    .find(|d| (d.0, d.1) == (*ra, *rb))
                    .map(|d| d.2)
                    .filter(|e| {
                        sitios
                            .iter()
                            .any(|s| (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < 1e-3 * paso)
                    });
                let destino = match fijado {
                    Some(e) => e,
                    None => {
                        let Some(e) = repartido(p, &sitios) else {
                            continue;
                        };
                        self.destinos.retain(|d| (d.0, d.1) != (*ra, *rb));
                        self.destinos.push((*ra, *rb, e));
                        e
                    }
                };
                cerca.push((cercano, *ra, *rb, [destino[0] - p[0], destino[1] - p[1]]));
            }
        }
        cerca.sort_by(|a, b| a.0.total_cmp(&b.0));
        let f = 1.0 - (-RAPIDEZ * dt).exp();
        // cada pieza, una sola atracción por fotograma, la de su encaje más cercano : con dos a la vez
        // tiraban de ella hacia lados distintos
        let mut ocupadas: Vec<usize> = Vec::new();
        let mut movido = false;
        for (_, ra, rb, falta) in cerca {
            if ocupadas.contains(&ra) || ocupadas.contains(&rb) {
                continue;
            }
            ocupadas.extend([ra, rb]);
            let largo = falta[0].hypot(falta[1]);
            let llega = largo * (1.0 - f) < ENCAJE * paso;
            let mueve = if llega { 1.0 } else { f };
            for (k, p) in nodos.iter_mut().enumerate() {
                let w = if pieza[k] == ra {
                    -0.5
                } else if pieza[k] == rb {
                    0.5
                } else {
                    continue;
                };
                p.x += falta[0] * mueve * w;
                p.y += falta[1] * mueve * w;
            }
            movido = true;
            if llega {
                let desde_a = [nodos[rb].x - nodos[ra].x, nodos[rb].y - nodos[ra].y];
                self.uniones.push(Union { a: ra, b: rb, desde_a });
                self.destinos.retain(|d| (d.0, d.1) != (ra, rb));
            }
        }
        movido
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

    /// Las celdas de dos racimos, en la misma rejilla y tocándose cara con cara sin solaparse.
    fn encajados(a: &Nodo, b: &Nodo) -> bool {
        let celdas = |p: &Nodo| -> Vec<[f32; 2]> {
            centros(p.celdas, CELDA.alto, CELDA.separacion)
                .into_iter()
                .map(|c| [p.x + c[0], p.y + c[1]])
                .collect()
        };
        let (ca, cb) = (celdas(a), celdas(b));
        let rechazo = RechazoPar::de(paso());
        let mut tocan = false;
        for x in &ca {
            for y in &cb {
                let d = [y[0] - x[0], y[1] - x[1]];
                if rechazo.dentro(d) {
                    return false;
                }
                tocan |= vecinos(paso())
                    .iter()
                    .any(|v| (v[0] - d[0]).abs() < 1e-2 && (v[1] - d[1]).abs() < 1e-2);
            }
        }
        tocan
    }

    fn pasar(u: &mut UnionRacimos, nodos: &mut [Nodo], arrastrado: u32, pieza: bool, segundos: f32) {
        for _ in 0..(segundos * 60.0) as usize {
            u.unir(&escena(nodos.len() as u32), nodos, arrastrado, pieza, 1.0 / 60.0);
        }
    }

    /// Dos unidos, el de 7 y el de 2.
    fn unidos() -> ([Nodo; 2], UnionRacimos) {
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(3.4 * paso(), 0.0, 2)];
        let mut u = UnionRacimos::default();
        pasar(&mut u, &mut nodos, 0, false, 1.0);
        assert_eq!(u.uniones.len(), 1);
        assert_eq!(u.piezas_vistas(&escena(2), &nodos), u.piezas(2), "suelto, lo mismo");
        (nodos, u)
    }

    #[test]
    fn dos_que_se_acercan_encajan_y_se_unen() {
        let mut nodos = [nodo(0.0, 0.0, 5), nodo(3.2 * paso(), 7.0, 3)];
        let mut u = UnionRacimos::default();
        pasar(&mut u, &mut nodos, 0, false, 1.0);
        assert!(encajados(&nodos[0], &nodos[1]), "{nodos:?}");
        assert_eq!(u.uniones.len(), 1);
        assert_eq!(u.piezas_vistas(&escena(2), &nodos), u.piezas(2), "suelto, lo mismo");
    }

    /// En reposo, `unir` devuelve lo mismo sin mover nada, y un ulp movido en un nodo se nota:
    /// el que está unido vuelve a su sitio exacto en vez de quedarse un ulp fuera.
    #[test]
    fn en_reposo_un_ulp_se_nota() {
        let (mut nodos, mut u) = unidos();
        let quietos = nodos;
        for _ in 0..3 {
            assert!(!u.unir(&escena(2), &mut nodos, 0, false, 1.0 / 60.0));
            assert_eq!(nodos, quietos);
        }
        nodos[1].x = f32::from_bits(nodos[1].x.to_bits().wrapping_add(1));
        u.unir(&escena(2), &mut nodos, 0, false, 1.0 / 60.0);
        assert_eq!(nodos, quietos, "seguir lo devuelve a su sitio");
    }

    /// En reposo, un `dt` con otros bits en cada llamada —como el que sale de un reloj— se
    /// reutiliza igual que con el `dt` fijo, y da los mismos bits que recalcular a la fuerza.
    #[test]
    fn en_reposo_con_dt_de_reloj_se_reutiliza() {
        let (mut nodos, mut u) = unidos();
        let quietos = nodos;
        assert!(!u.unir(&escena(2), &mut nodos, 0, false, 1.0 / 60.0), "ya quieto");
        assert_eq!(nodos, quietos);
        REUTILIZACIONES.with(|r| r.set(0));
        let base = (1.0f32 / 60.0).to_bits();
        for i in 0..8u32 {
            // un ulp arriba en las llamadas impares: el `dt` cambia de bits cada vez
            let dt = f32::from_bits(base + (i % 2));
            let dt_otro = f32::from_bits(base + ((i + 1) % 2));
            // recalcular a la fuerza con un `dt` da este resultado:
            let mut recalculados = quietos;
            u.quietud = None;
            let movio_recalculando = u.unir(&escena(2), &mut recalculados, 0, false, dt);
            // y reutilizar con el otro `dt` tiene que dar lo mismo, reutilizando de verdad:
            let antes = REUTILIZACIONES.with(|r| r.get());
            let movio = u.unir(&escena(2), &mut nodos, 0, false, dt_otro);
            assert_eq!(REUTILIZACIONES.with(|r| r.get()), antes + 1, "con otro dt se reutiliza");
            assert_eq!(movio, movio_recalculando, "el mismo resultado que recalcular");
            assert_eq!(nodos, recalculados, "los mismos bits que recalcular");
            assert_eq!(nodos, quietos, "sin tocar los nodos");
        }
    }

    /// El arrastrado sin Mayús tenido justo en su sitio de encaje: `unir` lo recoloca en el
    /// mismo sitio y devuelve que movió en cada llamada, así que esa llamada no vale como
    /// reposo aunque los nodos queden bit a bit igual.
    #[test]
    fn tenido_en_su_encaje_no_es_reposo() {
        let mut nodos = [nodo(0.0, 0.0, 5), nodo(3.2 * paso(), 7.0, 3)];
        let mut u = UnionRacimos::default();
        assert!(u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0), "salta al encaje");
        let en_el_encaje = nodos;
        for _ in 0..4 {
            assert!(
                u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0),
                "lo recoloca en cada llamada, aunque ya esté en su sitio"
            );
            assert_eq!(nodos, en_el_encaje, "y lo deja donde estaba");
        }
    }

    /// Si quien integra aparta a uno menos que el umbral de `seguir` y `unir` lo devuelve a su
    /// sitio sin contarlo como movimiento, esa llamada cambió un nodo: no vale como reposo, y
    /// al apartarlo otra vez `unir` lo tiene que volver a poner.
    #[test]
    fn un_desvio_que_vuelve_no_es_reposo() {
        let (mut nodos, mut u) = unidos();
        let quietos = nodos;
        let fuera = quietos[1].x + 5.0e-5;
        assert_ne!(fuera.to_bits(), quietos[1].x.to_bits(), "el desvío es otro bit");
        for _ in 0..4 {
            nodos[1].x = fuera;
            assert!(
                !u.unir(&escena(2), &mut nodos, 0, false, 1.0 / 60.0),
                "por debajo del umbral no cuenta como movido"
            );
            assert_eq!(nodos, quietos, "pero seguir lo devuelve a su sitio en cada llamada");
        }
    }

    /// Con una pieza tenida con Mayús y quieta dentro de la vista, cambiar cualquiera de los
    /// campos de los que sale la vista de modo que la pieza quede fuera se tiene que notar:
    /// `unir` la vuelve a meter en vez de devolver el reposo guardado.
    #[test]
    fn en_reposo_cada_campo_de_la_vista_se_nota() {
        let vista = Escena {
            centro_x: 250.0,
            centro_y: 200.0,
            ancho: 800,
            alto: 600,
            ..escena(2)
        };
        for cambio in 0..5 {
            let (mut nodos, mut u) = unidos();
            let mut e = vista;
            for _ in 0..3 {
                assert!(
                    !u.unir(&e, &mut nodos, 1, true, 1.0 / 60.0),
                    "dentro de la vista y quieta"
                );
            }
            match cambio {
                0 => e.centro_x = 5000.0,
                1 => e.centro_y = 5000.0,
                2 => e.escala = 4.0,
                3 => e.ancho = 150,
                _ => e.alto = 150,
            }
            assert!(
                u.unir(&e, &mut nodos, 1, true, 1.0 / 60.0),
                "el cambio {cambio} deja la pieza fuera y se nota"
            );
        }
    }

    /// Tras fotogramas en reposo, acercar uno lo atrae como siempre: el reposo no se queda pegado.
    #[test]
    fn tras_el_reposo_se_siguen_atrayendo() {
        let mut nodos = [nodo(0.0, 0.0, 5), nodo(20.0 * paso(), 0.0, 3)];
        let mut u = UnionRacimos::default();
        for _ in 0..3 {
            assert!(!u.unir(&escena(2), &mut nodos, 0, false, 1.0 / 60.0));
        }
        nodos[1].x = 3.2 * paso();
        nodos[1].y = 7.0;
        pasar(&mut u, &mut nodos, 0, false, 1.0);
        assert!(encajados(&nodos[0], &nodos[1]), "{nodos:?}");
        assert_eq!(u.uniones.len(), 1);
    }

    #[test]
    fn los_lejanos_no_se_atraen() {
        let mut nodos = [nodo(0.0, 0.0, 5), nodo(20.0 * paso(), 0.0, 3)];
        let antes = nodos;
        let mut u = UnionRacimos::default();
        pasar(&mut u, &mut nodos, 0, false, 1.0);
        assert_eq!(nodos, antes);
    }

    #[test]
    fn tres_se_unen_en_una_pieza() {
        let mut nodos = [
            nodo(0.0, 0.0, 5),
            nodo(3.3 * paso(), 0.5, 3),
            nodo(0.4, 3.0 * paso(), 4),
        ];
        let mut u = UnionRacimos::default();
        pasar(&mut u, &mut nodos, 0, false, 2.0);
        let pieza = piezas(3, &u.uniones);
        assert!(pieza.iter().all(|&p| p == pieza[0]), "{:?} {nodos:?}", u.uniones);
    }

    #[test]
    fn el_arrastrado_salta_al_sitio_mas_cercano_al_raton_y_el_otro_no_se_mueve() {
        let mut u = UnionRacimos::default();
        // el ratón deja el de 3 cerca del de 7, por varios lados : salta a un encaje cada vez
        for ang in [0.0_f32, 1.0, 2.0, 3.0, 4.0, 5.0] {
            let mut nodos = [
                nodo(0.0, 0.0, 7),
                nodo(3.3 * paso() * ang.cos(), 3.3 * paso() * ang.sin(), 3),
            ];
            let raton = [nodos[1].x, nodos[1].y];
            u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0);
            assert_eq!((nodos[0].x, nodos[0].y), (0.0, 0.0), "el otro no se mueve");
            assert!(encajados(&nodos[0], &nodos[1]), "{ang}: {nodos:?}");
            assert!(
                (nodos[1].x - raton[0]).hypot(nodos[1].y - raton[1]) < ALCANCE * paso(),
                "cerca del ratón"
            );
        }
    }

    #[test]
    fn lejos_de_todos_va_suelto() {
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(10.0 * paso(), 1.0, 3)];
        let antes = nodos;
        UnionRacimos::default().unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0);
        assert_eq!(nodos, antes);
    }

    /// Mientras el choque no lo saca de su encaje, se ve en su pieza aunque la unión ya lo quiera en
    /// otro sitio, lejos: antes se veía fuera, y los canales de las dos cambiaban de golpe.
    #[test]
    fn se_ve_en_su_pieza_mientras_sigue_encajado() {
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(3.3 * paso(), 2.0, 3)];
        let mut u = UnionRacimos::default();
        u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0);
        let encajado = nodos;
        // el ratón, lejos de todo: la unión lo deja allí, pero el choque aún no lo ha movido
        nodos[1].x = 12.0 * paso();
        u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0);
        assert_eq!(
            u.piezas_vistas(&escena(2), &encajado),
            vec![0, 0],
            "donde está, encajado"
        );
        assert_eq!(
            u.piezas_vistas(&escena(2), &nodos),
            vec![0, 1],
            "donde la unión, ya fuera"
        );
    }

    #[test]
    fn al_soltarlo_encajado_se_une_y_mientras_se_ve_ya_unido() {
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(3.3 * paso(), 2.0, 3)];
        let mut u = UnionRacimos::default();
        u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0);
        assert!(u.uniones.is_empty(), "mientras se arrastra, no");
        assert_eq!(u.piezas(2), vec![0, 1], "para el choque, aparte");
        assert_eq!(
            u.piezas_vistas(&escena(2), &nodos),
            vec![0, 0],
            "pero se ve ya en su pieza"
        );
        u.unir(&escena(2), &mut nodos, 0, false, 1.0 / 60.0);
        assert_eq!(u.uniones.len(), 1);
        assert_eq!(u.piezas_vistas(&escena(2), &nodos), u.piezas(2), "suelto, lo mismo");
    }

    #[test]
    fn arrastrar_uno_unido_lo_saca_de_su_pieza() {
        let (mut nodos, mut u) = unidos();
        let quieto = nodos[0];
        nodos[1].x += 10.0 * paso();
        u.unir(&escena(2), &mut nodos, 2, false, 1.0 / 60.0);
        assert!(u.uniones.is_empty());
        assert_eq!(nodos[0], quieto, "el otro se queda");
    }

    #[test]
    fn con_mayus_lleva_la_pieza_entera() {
        let (mut nodos, mut u) = unidos();
        let desde = [nodos[1].x - nodos[0].x, nodos[1].y - nodos[0].y];
        for _ in 0..30 {
            nodos[0].x += 0.3 * paso();
            nodos[0].y -= 0.1 * paso();
            u.unir(&escena(2), &mut nodos, 1, true, 1.0 / 60.0);
        }
        assert_eq!(u.uniones.len(), 1, "sigue unida");
        assert!((nodos[1].x - nodos[0].x - desde[0]).abs() < 1e-3 && (nodos[1].y - nodos[0].y - desde[1]).abs() < 1e-3);
    }

    /// La unión y el choque juntos, como en quien integra, sin tocar nada: sea cual sea la colocación,
    /// acaban quietos y sin solaparse. Antes, en unas pocas, temblaban y se iban de lado sin parar
    /// (destinos de pares de racimos que se contradecían, sitios a los que no se llegaba en línea
    /// recta, y el choque deshaciendo piezas que la unión volvía a juntar).
    #[test]
    fn sin_tocarlos_acaban_quietos() {
        use super::super::choque::ChoqueRacimos;
        let celdas = [5u32, 3, 10, 7, 2, 4];
        for semilla in [
            116u32, 173, 23, 26, 30, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18,
        ] {
            let mut s = semilla.wrapping_mul(2_654_435_761).wrapping_add(12345);
            let mut azar = || {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (s >> 8) as f32 / 16_777_216.0
            };
            let mut nodos: Vec<Nodo> = celdas
                .iter()
                .map(|&c| nodo((azar() - 0.5) * 10.0 * paso(), (azar() - 0.5) * 10.0 * paso(), c))
                .collect();
            let e = escena(6);
            let mut u = UnionRacimos::default();
            let mut choque = ChoqueRacimos::default();
            let mut antes = nodos.clone();
            let mut recorrido = 0.0;
            let mut sin_solape = false;
            for f in 0..900 {
                u.unir(&e, &mut nodos, 0, false, 1.0 / 60.0);
                sin_solape = choque.separar(&e, &mut nodos, 0, &u.piezas(6), 1.0 / 60.0);
                if f >= 600 {
                    recorrido += nodos
                        .iter()
                        .zip(&antes)
                        .map(|(a, b)| (a.x - b.x).hypot(a.y - b.y))
                        .sum::<f32>();
                }
                antes = nodos.clone();
            }
            assert!(
                recorrido < 0.01 * paso(),
                "{semilla}: se movieron {} pasos",
                recorrido / paso()
            );
            assert!(sin_solape, "{semilla}: solapados");
        }
    }

    /// Arrastrado hacia una muesca de la vista (su hueco, arriba a la derecha), ninguna celda entra en
    /// ella: se queda contra su borde, como contra los de la vista.
    #[test]
    fn arrastrado_contra_la_muesca_no_entra() {
        use super::super::camara::vista;
        use super::super::choque::ChoqueRacimos;
        use super::super::racimo::radio_racimo;
        let mut e = Escena {
            escala: 1.5,
            factor_radio: 1.0,
            cuenta_nodos: 1,
            ancho: 1920,
            alto: 1080,
            ..Escena::default()
        };
        let v = vista(&e).expect("hay vista");
        e.hueco = [v[2] - 300.0, v[1], v[2], v[1] + 200.0];
        let h = e.hueco;
        let m = CELDA.alto * 0.5;
        let entra = |p: &Nodo| {
            centros(p.celdas, CELDA.alto, CELDA.separacion).iter().any(|c| {
                let (x, y) = (p.x + c[0], p.y + c[1]);
                x + m > h[0] + 1e-2 && x - m < h[2] - 1e-2 && y + m > h[1] + 1e-2 && y - m < h[3] - 1e-2
            })
        };
        // desde abajo a la izquierda, en diagonal hacia la esquina de la muesca y más allá
        let mut nodos = vec![Nodo {
            radio: radio_racimo(5),
            ..nodo(0.0, 0.0, 5)
        }];
        let mut u = UnionRacimos::default();
        let mut choque = ChoqueRacimos::default();
        let mut raton = [0.0_f32, 0.0];
        for f in 0..400 {
            raton = [raton[0] + 2.0, raton[1] - 1.2];
            let (ax, ay) = (v[2] - nodos[0].radio * 0.7, v[3] - nodos[0].radio * 0.7);
            nodos[0].x = raton[0].clamp(-ax, ax);
            nodos[0].y = raton[1].clamp(-ay, ay);
            u.unir(&e, &mut nodos, 1, false, 1.0 / 60.0);
            choque.separar(&e, &mut nodos, 1, &u.piezas(1), 1.0 / 60.0);
            assert!(!entra(&nodos[0]), "{f}: en la muesca {:?}", nodos[0]);
        }
    }

    /// Una pieza arrastrada con Mayús contra un borde y contra una esquina, empujando a otra: nada
    /// se solapa y ninguna celda sale de la vista. Antes, el resto de la pieza salía (solo se frenaba
    /// el racimo agarrado), su gota costaba el doble en la GPU, y empujaba a la otra hasta solaparla.
    #[test]
    fn con_mayus_contra_el_borde_nada_sale_ni_se_solapa() {
        use super::super::camara::vista;
        use super::super::choque::ChoqueRacimos;
        use super::super::racimo::radio_racimo;
        let e = Escena {
            escala: 1.5,
            factor_radio: 1.0,
            cuenta_nodos: 6,
            ancho: 1920,
            alto: 1080,
            ..Escena::default()
        };
        let v = vista(&e).expect("hay vista");
        let celdas = [5u32, 3, 10, 7, 2, 4];
        let sale = |nodos: &[Nodo]| -> f32 {
            let m = CELDA.alto * 0.5;
            nodos
                .iter()
                .flat_map(|p| {
                    centros(p.celdas, CELDA.alto, CELDA.separacion)
                        .into_iter()
                        .map(move |c| [p.x + c[0], p.y + c[1]])
                })
                .map(|[x, y]| (x + m - v[2]).max(v[0] - x + m).max(y + m - v[3]).max(v[1] - y + m))
                .fold(0.0, f32::max)
        };
        for (raton_paso, otra) in [([6.0, -3.0], [560.0, -300.0]), ([6.0, 0.0], [450.0, -40.0])] {
            let p = paso();
            let pos = [
                [-300.0, 0.0],
                [-300.0 + 2.6 * p, 0.0],
                [-300.0 + 1.3 * p, 2.4 * p],
                otra,
                [otra[0] - 2.6 * p, otra[1]],
                [otra[0] - 1.3 * p, otra[1] + 2.4 * p],
            ];
            let mut nodos: Vec<Nodo> = celdas
                .iter()
                .zip(pos)
                .map(|(&c, [x, y])| Nodo {
                    radio: radio_racimo(c),
                    ..nodo(x, y, c)
                })
                .collect();
            let mut u = UnionRacimos::default();
            let mut choque = ChoqueRacimos::default();
            for _ in 0..600 {
                u.unir(&e, &mut nodos, 0, false, 1.0 / 60.0);
                choque.separar(&e, &mut nodos, 0, &u.piezas(6), 1.0 / 60.0);
            }
            // como el visor: el agarrado, donde lo deja el ratón, acotado a la vista
            let mut raton = [nodos[2].x, nodos[2].y];
            for f in 0..300 {
                raton = [raton[0] + raton_paso[0], raton[1] + raton_paso[1]];
                let (ax, ay) = (v[2] - nodos[2].radio * 0.7, v[3] - nodos[2].radio * 0.7);
                nodos[2].x = raton[0].clamp(-ax, ax);
                nodos[2].y = raton[1].clamp(-ay, ay);
                u.unir(&e, &mut nodos, 3, true, 1.0 / 60.0);
                assert!(
                    choque.separar(&e, &mut nodos, 3, &u.piezas(6), 1.0 / 60.0),
                    "{f}: solapados"
                );
                assert!(sale(&nodos) < 1e-2, "{f}: sale {} de la vista", sale(&nodos));
            }
        }
    }

    /// Una pieza arrastrada con Mayús a saltos de ratón grandes es un cuerpo rígido: ningún racimo se
    /// aparta de su sitio en ella. Antes se corregía cada unión a medias unas vueltas y un racimo se
    /// apartaba hasta 4,4 pasos, montándose sobre los suyos.
    #[test]
    fn con_mayus_la_pieza_no_se_deforma() {
        use super::super::choque::ChoqueRacimos;
        let p = paso();
        let celdas = [5u32, 3, 10, 7, 2, 4];
        let mut nodos: Vec<Nodo> = celdas
            .iter()
            .enumerate()
            .map(|(k, &c)| nodo((k % 3) as f32 * 2.6 * p, (k / 3) as f32 * 2.4 * p, c))
            .collect();
        let e = escena(6);
        let mut u = UnionRacimos::default();
        let mut choque = ChoqueRacimos::default();
        for _ in 0..600 {
            u.unir(&e, &mut nodos, 0, false, 1.0 / 60.0);
            choque.separar(&e, &mut nodos, 0, &u.piezas(6), 1.0 / 60.0);
        }
        assert!(u.piezas(6).iter().all(|&q| q == 0), "una sola pieza: {:?}", u.piezas(6));
        let forma: Vec<[f32; 2]> = nodos.iter().map(|q| [q.x - nodos[0].x, q.y - nodos[0].y]).collect();
        for f in 0..120 {
            let salto = (1.0 + (f % 4) as f32) * p;
            nodos[5].x += salto * (f as f32 * 0.3).cos();
            nodos[5].y += salto * (f as f32 * 0.3).sin();
            u.unir(&e, &mut nodos, 6, true, 1.0 / 60.0);
            assert!(choque.separar(&e, &mut nodos, 6, &u.piezas(6), 1.0 / 60.0));
            for (q, s) in nodos.iter().zip(&forma) {
                let d = [q.x - nodos[0].x - s[0], q.y - nodos[0].y - s[1]];
                assert!(d[0].hypot(d[1]) < 1e-2, "{f}: se deforma {d:?}");
            }
        }
    }

    /// `ranuras` con sus rejillas da lo mismo, bit a bit, que barriendo todos los pares y todos
    /// los sitios ya salidos con cada candidato: la rejilla solo elige a quién se prueba.
    #[test]
    fn ranuras_da_lo_mismo_con_rejilla_que_barriendo() {
        fn barrido(pares: &[[f32; 2]], paso: f32) -> Vec<[f32; 2]> {
            let rechazo = RechazoPar::de(paso);
            let mut r: Vec<[f32; 2]> = Vec::new();
            for q in pares {
                for v in vecinos(paso) {
                    let e = [q[0] + v[0], q[1] + v[1]];
                    if r.iter()
                        .any(|s| (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < 1e-3 * paso)
                    {
                        continue;
                    }
                    if pares.iter().any(|x| rechazo.dentro([e[0] - x[0], e[1] - x[1]])) {
                        continue;
                    }
                    r.push(e);
                }
            }
            r.sort_by(|a, b| a[1].atan2(a[0]).total_cmp(&b[1].atan2(b[0])));
            r
        }
        let mut s = 987_654_321u32;
        let mut azar = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / 16_777_216.0
        };
        let bits = |v: Vec<[f32; 2]>| -> Vec<[u32; 2]> { v.iter().map(|e| [e[0].to_bits(), e[1].to_bits()]).collect() };
        for (cuantos, paso, lejos) in [
            (1usize, paso(), 1.0f32),
            (63, paso(), 4.0),
            (64, paso(), 4.0),
            (400, paso(), 9.0),
            (1500, paso(), 16.0),
            (300, paso() * 0.5, 9.0),
            (300, paso() * 37.0, 9.0),
            (200, paso(), 1.0e8),
            (200, 1e-30, 1.0e-28),
            (200, 1e30, 1.0e28),
        ] {
            let pares: Vec<[f32; 2]> = (0..cuantos)
                .map(|_| [(azar() - 0.5) * lejos * paso, (azar() - 0.5) * lejos * paso])
                .collect();
            assert_eq!(
                bits(ranuras(&pares, paso)),
                bits(barrido(&pares, paso)),
                "{cuantos} {paso}"
            );
        }
        for paso in [0.0f32, -3.0, f32::NAN, f32::INFINITY] {
            let pares: Vec<[f32; 2]> = (0..80)
                .map(|_| [(azar() - 0.5) * 90.0, (azar() - 0.5) * 90.0])
                .collect();
            assert_eq!(bits(ranuras(&pares, paso)), bits(barrido(&pares, paso)), "paso {paso}");
        }
    }

    /// Lo que `umbral_ajeno` descarta queda fuera de la envolvente en todo el camino: con el
    /// centro movido hacia el ajeno todo lo que una pieza se puede mover (la mitad de lo que
    /// más le falta para encajar), `fuera_de_envolvente` sigue dando que está fuera. Si el
    /// umbral se quedara corto en cualquiera de sus sumandos, alguna de estas muestras
    /// caería dentro y la prueba fallaría.
    #[test]
    fn lo_que_el_umbral_de_ajenos_descarta_queda_fuera_en_todo_el_camino() {
        let mut s = 555_777_111u32;
        let mut azar = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / 16_777_216.0
        };
        for _ in 0..20_000 {
            let paso = 0.5 + azar() * 20.0;
            let radio_cs = azar() * 12.0 * paso;
            let radio_o = azar() * 12.0 * paso;
            let max_falta = azar() * 30.0 * paso;
            let umbral = umbral_ajeno(radio_cs, radio_o, paso, max_falta);
            // justo por fuera del umbral: descartado por la cuenta que guarda los ajenos
            let lejos = umbral + (0.01 + 0.1 * azar()) * paso;
            let angulo = azar() * std::f32::consts::TAU;
            let d = [lejos * angulo.cos(), lejos * angulo.sin()];
            assert!(
                d[0] * d[0] + d[1] * d[1] > umbral * umbral,
                "la muestra queda descartada"
            );
            // el centro, movido hacia el ajeno todo lo que la pieza se puede mover:
            let queda = lejos - max_falta * 0.5;
            assert!(queda > 0.0, "ni aun moviéndose de golpe se llega al ajeno");
            let movido = [d[0] * queda / lejos, d[1] * queda / lejos];
            assert!(
                fuera_de_envolvente(movido, radio_cs, radio_o, paso),
                "paso {paso} radios {radio_cs} y {radio_o}, falta {max_falta}, lejos {lejos}"
            );
        }
    }

    /// `ranuras` con pares en los extremos: separados por más celdas de las que caben en un
    /// entero, o junto al mayor `f32` con un paso enorme. La cuenta de la rejilla no puede
    /// desbordar (en depuración eso sería un pánico), y el resultado es el del barrido.
    #[test]
    fn ranuras_en_los_extremos_no_desborda() {
        fn barrido(pares: &[[f32; 2]], paso: f32) -> Vec<[f32; 2]> {
            let rechazo = RechazoPar::de(paso);
            let mut r: Vec<[f32; 2]> = Vec::new();
            for q in pares {
                for v in vecinos(paso) {
                    let e = [q[0] + v[0], q[1] + v[1]];
                    if r.iter()
                        .any(|s| (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < 1e-3 * paso)
                    {
                        continue;
                    }
                    if pares.iter().any(|x| rechazo.dentro([e[0] - x[0], e[1] - x[1]])) {
                        continue;
                    }
                    r.push(e);
                }
            }
            r.sort_by(|a, b| a[1].atan2(a[0]).total_cmp(&b[1].atan2(b[0])));
            r
        }
        let mut s = 123_456_789u32;
        let mut azar = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / 16_777_216.0
        };
        let bits = |v: Vec<[f32; 2]>| -> Vec<[u32; 2]> { v.iter().map(|e| [e[0].to_bits(), e[1].to_bits()]).collect() };
        let nube = |azar: &mut dyn FnMut() -> f32, en: f32, ancho: f32| -> Vec<[f32; 2]> {
            (0..80).map(|_| [en + azar() * ancho, azar() * 300.0]).collect()
        };
        let casos: Vec<(Vec<[f32; 2]>, f32)> = vec![
            (nube(&mut azar, 0.0, 1.0e30), paso()),
            (nube(&mut azar, 0.0, 1.0e21), paso()),
            (nube(&mut azar, 0.0, 6.0e20), paso()),
            (
                nube(&mut azar, 3.39e38, 1.3e36)
                    .into_iter()
                    .map(|q| [q[0].min(f32::MAX), q[1] * 1.0e34])
                    .collect(),
                1.0e36,
            ),
        ];
        for (pares, paso) in &casos {
            assert_eq!(bits(ranuras(pares, *paso)), bits(barrido(pares, *paso)), "paso {paso}");
            // girados: los mismos casos estirados en y
            let girados: Vec<[f32; 2]> = pares.iter().map(|q| [q[1], q[0]]).collect();
            assert_eq!(
                bits(ranuras(&girados, *paso)),
                bits(barrido(&girados, *paso)),
                "paso {paso}, girados"
            );
        }
    }

    /// `ranuras` con la rejilla de verdad: pares sueltos en una nube que la rejilla sí acota,
    /// y junto a cada uno otro en la punta de arriba o de abajo del hexágono de uno de sus
    /// sitios, a entre 1 y 1,15 pasos en vertical. Ahí es donde una celda de rejilla más
    /// estrecha que el hexágono (su vértice está a 1,1547 pasos) dejaría de ver al par de la
    /// punta y sacaría un sitio que el barrido completo descarta.
    #[test]
    fn ranuras_con_rejilla_en_las_puntas() {
        fn barrido(pares: &[[f32; 2]], paso: f32) -> Vec<[f32; 2]> {
            let rechazo = RechazoPar::de(paso);
            let mut r: Vec<[f32; 2]> = Vec::new();
            for q in pares {
                for v in vecinos(paso) {
                    let e = [q[0] + v[0], q[1] + v[1]];
                    if r.iter()
                        .any(|s| (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < 1e-3 * paso)
                    {
                        continue;
                    }
                    if pares.iter().any(|x| rechazo.dentro([e[0] - x[0], e[1] - x[1]])) {
                        continue;
                    }
                    r.push(e);
                }
            }
            r.sort_by(|a, b| a[1].atan2(a[0]).total_cmp(&b[1].atan2(b[0])));
            r
        }
        let mut s = 123_456_789u32;
        let mut azar = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as f32 / 16_777_216.0
        };
        let bits = |v: Vec<[f32; 2]>| -> Vec<[u32; 2]> { v.iter().map(|e| [e[0].to_bits(), e[1].to_bits()]).collect() };
        for (factor, lejos) in [(1.0f32, 0.0f32), (1.0, 1.0e6), (0.05, 0.0), (37.0, 0.0)] {
            let paso = paso() * factor;
            for _ in 0..8 {
                // pares sueltos, y junto a cada uno otro en la punta (arriba o abajo) del
                // hexágono de uno de sus sitios, entre 1 y 1,15 pasos en vertical
                let mut pares: Vec<[f32; 2]> = Vec::with_capacity(600);
                for _ in 0..300 {
                    let q = [lejos + azar() * 150.0 * paso, lejos + azar() * 150.0 * paso];
                    let v = vecinos(paso)[(azar() * 6.0) as usize % 6];
                    let alto = 1.0 + azar() * 0.15;
                    let lado = (azar() - 0.5) * 3.2 * (1.15 - alto);
                    let signo = if azar() < 0.5 { 1.0 } else { -1.0 };
                    pares.push(q);
                    pares.push([q[0] + v[0] + lado * paso, q[1] + v[1] + signo * alto * paso]);
                }
                assert_eq!(
                    bits(ranuras(&pares, paso)),
                    bits(barrido(&pares, paso)),
                    "factor {factor} lejos {lejos}"
                );
            }
        }
    }
}
