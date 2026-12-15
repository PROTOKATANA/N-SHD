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

use std::collections::HashMap;

use super::camara::vista;
use super::choque::dentro;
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
    /// Tope de bytes de la caché solo en pruebas; None, el presupuesto normal.
    #[cfg(test)]
    tope_cache_ranuras: Option<usize>,
}

/// Presupuesto de la caché de ranuras, en bytes: al pasarlo se vacía entera (determinista, y
/// vaciar no cambia ningún resultado, solo recalcula). Una entrada que sola pasa del presupuesto
/// no se guarda.
const PRESUPUESTO_CACHE_RANURAS: usize = 16 * 1024 * 1024;

/// Ver el puente.
pub fn union_racimos() -> Box<UnionRacimos> {
    Box::default()
}

/// Los seis vecinos de una celda en la rejilla, a un paso: de 60 en 60 grados desde la horizontal.
fn vecinos(paso: f32) -> [[f32; 2]; 6] {
    let (x, y) = (paso * 0.5, paso * ANCHO);
    [[paso, 0.0], [x, y], [-x, y], [-paso, 0.0], [-x, -y], [x, -y]]
}

/// Los sitios de encaje de dos racimos: lo que tendría que ir del primero al segundo para que se
/// toquen cara con cara en la rejilla sin solaparse, cada uno una vez, por su ángulo alrededor del
/// primero. `pares`, lo que va de cada celda del segundo a cada una del primero (como en el choque).
fn ranuras(pares: &[[f32; 2]], paso: f32) -> Vec<[f32; 2]> {
    let mut r: Vec<[f32; 2]> = Vec::new();
    for q in pares {
        for v in vecinos(paso) {
            let e = [q[0] + v[0], q[1] + v[1]];
            if r.iter()
                .any(|s| (s[0] - e[0]).abs() + (s[1] - e[1]).abs() < 1e-3 * paso)
            {
                continue;
            }
            if pares.iter().any(|x| dentro([e[0] - x[0], e[1] - x[1]], paso)) {
                continue;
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

/// Si el centro del otro, a `lejos` de `en`, queda fuera de la envolvente, ningún par de celdas
/// puede caer dentro del hexágono de `dentro`: por el triángulo, todo `d` de un par cumple
/// `|d| >= |lejos| - radio_cs - radio_o`, y dentro exige `|d|` menor que la circunradio del
/// hexágono, `(paso - 1e-3) / cos(30°) < paso * 1,1547 < paso * 1,25`. La demostración descuenta
/// el redondeo de f32 al formar `en + c - nodo - q` frente a `en - nodo` (medio ulp de la
/// coordenada, por 0,71): vale mientras ese error sea mucho menor que el margen
/// `paso * (1,25 - 1,1547)`, es decir, con coordenadas por debajo de unas 2^25 unidades de mundo
/// a factor 1 (el límite escala con el paso, y por tanto con el factor). Más lejos, un par justo
/// en un vértice podría rechazarse sin serlo; allí hay que caer al cálculo par a par.
fn fuera_de_envolvente(lejos: [f32; 2], radio_cs: f32, radio_o: f32, paso: f32) -> bool {
    let umbral = radio_cs + radio_o + paso * 1.25;
    lejos[0] * lejos[0] + lejos[1] * lejos[1] > umbral * umbral
}

/// Lleva la pieza del racimo `k` entera dentro de la vista `v` (mundo), con todas las celdas de sus
/// racimos; si no cabe, centrada. Quien integra solo frena al racimo que lleva el cursor, y el resto
/// de su pieza salía de la vista: su gota, con el centro fuera, se aplastaba contra el borde y
/// costaba el doble en la GPU (0,87 ms frente a 0,43), y la pieza empujaba a otras contra el borde
/// hasta solaparlas. Devuelve si la movió.
fn dentro_de_la_vista(
    nodos: &mut [Nodo],
    celdas: &[Option<Vec<[f32; 2]>>],
    pieza: &[usize],
    k: usize,
    v: [f32; 4],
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
    let (mx, my) = (mover(x0, x1, v[0], v[2]), mover(y0, y1, v[1], v[3]));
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
    (0..nodos.len()).any(|o| {
        let Some(co) = celdas.get(o).and_then(Option::as_ref).filter(|_| o != k) else {
            return false;
        };
        let p = [en[0] - nodos[o].x, en[1] - nodos[o].y];
        pares(co, ck).iter().any(|q| dentro([p[0] - q[0], p[1] - q[1]], paso))
    })
}

/// Las uniones que tendría `k` si se soltara ahora: con cada racimo que toque encajado.
fn encajes(nodos: &[Nodo], celdas: &[Option<Vec<[f32; 2]>>], k: usize, paso: f32) -> Vec<Union> {
    let Some(ck) = &celdas[k] else {
        return Vec::new();
    };
    let mut uniones = Vec::new();
    for (o, co) in celdas.iter().enumerate() {
        let Some(co) = co.as_ref().filter(|_| o != k) else {
            continue;
        };
        let p = [nodos[k].x - nodos[o].x, nodos[k].y - nodos[o].y];
        let encajado = ranuras(&pares(co, ck), paso)
            .iter()
            .any(|e| (e[0] - p[0]).hypot(e[1] - p[1]) < ENCAJE * paso);
        if encajado {
            uniones.push(Union { a: o, b: k, desde_a: p });
        }
    }
    uniones
}

impl UnionRacimos {
    /// Solo en pruebas: baja el presupuesto de la caché para forzar su vaciado.
    #[cfg(test)]
    pub(crate) fn limitar_cache_ranuras(&mut self, bytes: usize) {
        self.tope_cache_ranuras = Some(bytes);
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

    /// Ver el puente. La pieza de cada uno de los `n` primeros racimos: el número de su primer racimo.
    pub fn piezas(&self, n: u32) -> Vec<u32> {
        let uniones: Vec<Union> = self
            .uniones
            .iter()
            .filter(|u| u.a < n as usize && u.b < n as usize)
            .copied()
            .collect();
        piezas(n as usize, &uniones).into_iter().map(|p| p as u32).collect()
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
            uniones.extend(encajes(nodos, &celdas, k, paso));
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
            movido |= dentro_de_la_vista(nodos, &celdas, &piezas(n, &self.uniones), k, v, factor);
        }
        movido |= self.atraer(nodos, &celdas, arrastrado, paso, vista(escena), dt);
        // a lo que está encajado el arrastrado, tras moverse todo
        self.provisionales = match ahora {
            Some((k, false)) => encajes(nodos, &celdas, k, paso),
            _ => Vec::new(),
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
        self.uniones.extend(encajes(nodos, celdas, k, paso));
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
        v: Option<[f32; 4]>,
        dt: f32,
    ) -> bool {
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
        // si las celdas `cs`, puestas desde `en`, caben enteras en la vista : un encaje que deja una
        // pieza fuera no vale (el choque la volvería a meter, contra la atracción)
        let medio = CELDA.alto * 0.5 * paso / (CELDA.alto * ANCHO + CELDA.separacion);
        let en_la_vista = |cs: &[[f32; 2]], en: [f32; 2]| {
            v.is_none_or(|v| {
                cs.iter().all(|c| {
                    let (x, y) = (en[0] + c[0], en[1] + c[1]);
                    x - medio >= v[0] && x + medio <= v[2] && y - medio >= v[1] && y + medio <= v[3]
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
        // si las celdas `cs`, puestas desde `en`, se solapan con algún racimo que no sea de `fuera`.
        // Rechazo envolvente (bit a bit igual, ver `fuera_de_envolvente`): saltar esos pares no
        // cambia el resultado.
        let solapa_con_otros = |cs: &[[f32; 2]], radio_cs: f32, en: [f32; 2], fuera: &[usize]| {
            (0..n).any(|o| {
                let Some(co) = celdas[o].as_ref().filter(|_| !fuera.contains(&o)) else {
                    return false;
                };
                let lejos = [en[0] - nodos[o].x, en[1] - nodos[o].y];
                if fuera_de_envolvente(lejos, radio_cs, radios[o], paso) {
                    return false;
                }
                cs.iter().any(|c| {
                    co.iter().any(|q| {
                        let d = [en[0] + c[0] - nodos[o].x - q[0], en[1] + c[1] - nodos[o].y - q[1]];
                        dentro(d, paso)
                    })
                })
            })
        };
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
                let juntas: Vec<usize> = ma.iter().chain(mb).copied().collect();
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
                            let choca = t < tramos && entre.iter().any(|r| dentro([q[0] - r[0], q[1] - r[1]], paso));
                            let llega = t == tramos;
                            !choca
                                && !solapa_con_otros(ca, radio_cuerpo_a, en_a, &juntas)
                                && !solapa_con_otros(cb, radio_cuerpo_b, en_b, &juntas)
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
        let mut tocan = false;
        for x in &ca {
            for y in &cb {
                let d = [y[0] - x[0], y[1] - x[1]];
                if dentro(d, paso()) {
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

    /// El rechazo por envolvente nunca descarta un par que `dentro` daría por solapado, tampoco
    /// en las direcciones de los vértices del hexágono (a unas 1,1547 pasos del centro).
    #[test]
    fn rechazo_envolvente_contra_dentro() {
        let paso = paso();
        for k in 0..360 {
            let a = k as f32 * std::f32::consts::TAU / 360.0;
            let dir = [a.cos(), a.sin()];
            for m in [0.9f32, 1.0, 1.1, 1.1547, 1.2, 1.25, 1.3, 1.5, 2.0] {
                let lejos = [dir[0] * m * paso, dir[1] * m * paso];
                if fuera_de_envolvente(lejos, 0.0, 0.0, paso) {
                    assert!(!dentro(lejos, paso), "{k} {m}: {lejos:?} dentro");
                }
            }
            // con radios: las celdas que más se acercan entre los dos cuerpos
            for (ra, rb) in [
                (0.0f32, 0.0f32),
                (paso, 0.5 * paso),
                (2.0 * paso, paso),
                (0.3 * paso, 1.7 * paso),
            ] {
                for m in [0.5f32, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0] {
                    let lejos = [dir[0] * m * paso, dir[1] * m * paso];
                    if fuera_de_envolvente(lejos, ra, rb, paso) {
                        let c = [-dir[0] * ra, -dir[1] * ra];
                        let q = [dir[0] * rb, dir[1] * rb];
                        let d = [lejos[0] + c[0] - q[0], lejos[1] + c[1] - q[1]];
                        assert!(!dentro(d, paso), "{k} {m} {ra} {rb}: {d:?} dentro");
                    }
                }
            }
        }
        // en el vértice no se rechaza: queda por debajo del umbral de 1,25 pasos
        let vertice = [0.0, 1.1547 * paso];
        assert!(!fuera_de_envolvente(vertice, 0.0, 0.0, paso));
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
}
