//! Los racimos no se superponen: dos hexágonos de racimos distintos nunca quedan más cerca que dos
//! vecinos de un mismo racimo (la separación de la colmena). Es el choque de nodos (`nodos/choque.rs`)
//! con otra prueba de solape: allí, círculos; aquí, los hexágonos de cada racimo. Corrige las
//! posiciones directamente, como `forceCollide` de d3 pero sin depender de ninguna velocidad: actúa
//! también al arrastrar. Los racimos son rígidos: se aparta el nodo entero.
//!
//! Dos hexágonos iguales con la punta arriba se solapan si la diferencia de sus centros cae dentro
//! de un hexágono del doble de tamaño (su suma de Minkowski); con la separación, de apotema el paso
//! entre celdas. Salir de él por la cara más cercana es lo mínimo que hay que moverlos.
//!
//! El arrastrado va hacia donde lo pone la unión (el ratón, o su sitio de encaje) sin saltar: en
//! tramos de un cuarto de celda, y en cada uno aparta lo que toca (Katana, 2026-12-06: «en ningún caso
//! puede haber superposición»). Antes se ponía de golpe donde tocaba, y de un fotograma al siguiente
//! saltaba casi dos celdas (al encajar en otro sitio), y lo que pillaba a fondo salía de golpe por
//! donde quedaba más cerca, a veces por el otro lado: se veían pasar uno a través del otro. Ahora
//! no se mete en lo que encuentra: se desliza por su borde y lo rodea ([`CEDE`]); y si lo encuentra
//! de frente, sin nada que lo desvíe, va por su borde hacia el lado de donde quiere ir.
//!
//! Los bordes de la vista se cuentan desde la burbuja de cada racimo (sus celdas con su anillo), no
//! desde sus hexágonos: si no, la burbuja asomaba siempre por fuera (Katana, 2026-12-05). Arrastrando,
//! el racimo puede ir contra el borde con la burbuja asomando; al soltarlo, retrocede hasta que su
//! burbuja cabe ([`RETIRADA`]).
//!
//! El hueco de la escena (`Escena::hueco`, la muesca de una ventana) es un borde más: lo que entra en
//! él sale poco a poco por su lado más corto, sin salir de la vista, también si el hueco crece hasta
//! lo que tenía al lado; y el arrastrado se desliza por su borde, sin entrar con sus celdas (Katana,
//! 2026-12-16).

use std::collections::HashMap;

use super::camara::{Bordes, entra, fuera_del_hueco, hueco, vista};
use super::liquido::borde_burbuja;
use super::puente::{Escena, Nodo};
use super::racimo::{ANCHO, CELDA, centros};

/// Pasadas por llamada: apartar un par puede montar a uno sobre otro, o sacarlo de la vista, y la
/// pasada siguiente lo arregla.
pub const PASADAS: usize = 8;

/// Lo que se mueve un nodo al volver a la vista sin contar como devuelto por el borde (mundo): los
/// redondeos.
const HOLGURA_BORDE: f32 = 0.01;

/// 1/s: lo deprisa que retrocede de los bordes una pieza que se suelta contra ellos: cada segundo le
/// queda e^-RETIRADA de lo que le faltaba, así que arranca deprisa y llega suave.
pub const RETIRADA: f32 = 12.0;

/// 1/s: lo deprisa que el arrastrado va hacia donde lo pone la unión: cada segundo le queda e^-SEGUIR
/// de lo que le faltaba (en 40 ms, un tercio), así que no salta y llega suave.
pub const SEGUIR: f32 = 25.0;

/// En pasos entre celdas: lo más que avanza el arrastrado de una vez, entre dos repasos del choque.
/// Menos de media celda: lo que toca, lo toca por el lado por el que llega.
const TRAMO: f32 = 0.25;

/// De 0 a 1: lo que cede el arrastrado de lo que se solapa con otro (lo demás lo cede el otro). Del
/// todo: lo rodea sin moverlo (Katana, 2026-12-06: «(A) rodee (B)»). Si no cediera nada, lo que
/// encuentra de frente lo llevaría por delante todo el camino.
const CEDE: f32 = 1.0;

/// De 0 a 1: lo que tiene que avanzar un tramo del arrastrado, de lo que quería, para no contar como
/// atascado de frente contra otro.
const ATASCO: f32 = 0.5;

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

/// Lo que guarda el choque de un fotograma al siguiente: las celdas de cada racimo ya tejidas, y
/// dónde quedó cada nodo (de ahí sale el arrastrado, también el primer fotograma que se arrastra).
#[derive(Debug, Default)]
pub struct ChoqueRacimos {
    formas: HashMap<u32, Vec<[f32; 2]>>,
    quedaron: Vec<[f32; 2]>,
    /// Por qué lado rodea el arrastrado lo que tiene de frente (1, a la izquierda de donde lo
    /// devuelve; -1, a la derecha; 0, aún ninguno): el mismo mientras lo arrastra, para no ir y venir.
    rodeo: f32,
}

/// Ver el puente.
pub fn choque_racimos() -> Box<ChoqueRacimos> {
    Box::default()
}

/// Un racimo para el choque: sus celdas alrededor de su nodo (mundo), lo que cubre desde su centro y
/// la caja de su burbuja, respecto de su centro (x0, y0, x1, y1).
struct Racimo {
    celdas: Vec<[f32; 2]>,
    radio: f32,
    caja: [f32; 4],
}

/// La caja de la burbuja de un racimo, respecto de su centro: sus celdas pegadas a sus vecinas
/// (los lados, a su apotema; las puntas, arriba y abajo, a su radio) y lo que asoma su anillo.
fn caja_burbuja(celdas: &[[f32; 2]], radio: f32, factor: f32) -> [f32; 4] {
    let apotema = (CELDA.alto * ANCHO + CELDA.separacion) * 0.5 * factor;
    let punta = apotema / ANCHO;
    let borde = borde_burbuja(radio, factor);
    let mut caja = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for c in celdas {
        caja = [
            caja[0].min(c[0]),
            caja[1].min(c[1]),
            caja[2].max(c[0]),
            caja[3].max(c[1]),
        ];
    }
    [
        caja[0] - apotema - borde,
        caja[1] - punta - borde,
        caja[2] + apotema + borde,
        caja[3] + punta + borde,
    ]
}

impl ChoqueRacimos {
    /// Ver el puente. Aparta los racimos que se superponen. `arrastrado`: el índice + 1 del que lleva
    /// el cursor (0, ninguno). Ese, con su pieza, va de donde quedó hacia donde está ahora en `nodos`
    /// (donde lo pone la unión), con [`SEGUIR`], en tramos ([`TRAMO`]), y lo que toca lo rodea:
    /// cede él ([`CEDE`]), y si queda atascado de frente, va por el borde de lo que tiene delante. Con la vista de la escena, un racimo que un
    /// choque mueve vuelve a ella con toda su pieza (en nodos, los que ya estaban fuera no se tocaban;
    /// aquí, una pieza que quedaba fuera se quedaba así para siempre). Los nodos
    /// sin celdas no chocan. `piezas`, la pieza de cada racimo (`UnionRacimos::piezas`): se aparta la
    /// pieza entera, y los de una misma pieza no chocan. Con la vista, las piezas que no se arrastran
    /// y cuya burbuja asoma por un borde retroceden hacia dentro durante `dt` segundos ([`RETIRADA`]).
    /// Devuelve si quedaron sin superponerse.
    pub fn separar(&mut self, escena: &Escena, nodos: &mut [Nodo], arrastrado: u32, piezas: &[u32], dt: f32) -> bool {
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
                let caja = caja_burbuja(&celdas, p.radio, factor);
                Some(Racimo { celdas, radio, caja })
            })
            .collect();
        let cajas: Vec<Option<[f32; 4]>> = racimos.iter().map(|r| r.as_ref().map(|r| r.caja)).collect();
        // la apotema de la suma de dos celdas: el paso entre dos vecinas
        let paso = (CELDA.alto * ANCHO + CELDA.separacion) * factor;
        let v = vista(escena);
        let h = hueco(escena);
        let bordes = Bordes { vista: v, hueco: h };
        // las piezas que ya estaban en el hueco: salen de él poco a poco (`retirar`), no de golpe al
        // chocar (`acotar`), que las sacaba a través de lo que tuvieran al lado
        let en_hueco: Vec<bool> = match h {
            None => vec![false; n],
            Some(h) => {
                let dentro: Vec<bool> = (0..n)
                    .map(|k| cajas[k].is_some_and(|c| entra(en_mundo(c, nodos[k]), h)))
                    .collect();
                // el arrastrado no: no se retira, y al chocar no debe quedarse en el hueco
                let suya = |k: usize| arrastrado.is_some_and(|a| pieza[a] == pieza[k]);
                (0..n)
                    .map(|k| !suya(k) && (0..n).any(|m| pieza[m] == pieza[k] && dentro[m]))
                    .collect()
            }
        };
        let marco = Marco { bordes, en_hueco };
        // lo que se soltó contra un borde, hacia dentro, poco a poco; antes que el choque, que no
        // deja que lo que retrocede se meta en otro
        if v.is_some() {
            retirar(nodos, &racimos, &pieza, arrastrado, bordes, paso, dt);
        }
        // el arrastrado (con su pieza), de vuelta a donde quedó, y de ahí hacia donde lo pone la unión
        let destino = arrastrado.map(|k| [nodos[k].x, nodos[k].y]);
        let quedo = |k: usize| {
            self.quedaron
                .get(k)
                .copied()
                .filter(|q| q[0].is_finite() && q[1].is_finite())
        };
        let (tramo, tramos) = match (arrastrado, arrastrado.and_then(quedo)) {
            (Some(k), Some(antes)) if racimos[k].is_some() && self.quedaron.len() == n => {
                let falta = [nodos[k].x - antes[0], nodos[k].y - antes[1]];
                mover_pieza(nodos, &pieza, k, [-falta[0], -falta[1]]);
                let queda = (-SEGUIR * dt.max(0.0)).exp();
                // lo que le queda, si es menos que los redondeos, lo hace ya: si no, no llega nunca
                let parte = if falta[0].hypot(falta[1]) * queda <= HOLGURA_CHOQUE {
                    1.0
                } else {
                    1.0 - queda
                };
                let avance = [falta[0] * parte, falta[1] * parte];
                let tramos = (avance[0].hypot(avance[1]) / (TRAMO * paso)).ceil().max(1.0) as usize;
                ([avance[0] / tramos as f32, avance[1] / tramos as f32], tramos)
            }
            _ => ([0.0, 0.0], 1),
        };
        let mut separados = true;
        let largo = tramo[0].hypot(tramo[1]);
        for _ in 0..tramos {
            let (Some(k), Some(destino)) = (arrastrado, destino) else {
                separados = repasar(nodos, &racimos, &cajas, &pieza, paso, arrastrado, &marco);
                continue;
            };
            let antes = [nodos[k].x, nodos[k].y];
            mover_pieza(nodos, &pieza, k, tramo);
            sin_hueco(nodos, &racimos, &pieza, k, CELDA.alto * 0.5 * factor, marco.bordes);
            separados = repasar(nodos, &racimos, &cajas, &pieza, paso, arrastrado, &marco);
            let hecho = [nodos[k].x - antes[0], nodos[k].y - antes[1]];
            if largo <= 0.0 || hecho[0] * tramo[0] + hecho[1] * tramo[1] >= ATASCO * largo * largo {
                continue;
            }
            // atascado de frente: lo que lo devolvió es la normal de lo que tiene delante; va por su
            // borde, de lado, hacia donde está su destino (y si está justo detrás, por el lado de
            // siempre)
            let vuelta = [nodos[k].x - antes[0] - tramo[0], nodos[k].y - antes[1] - tramo[1]];
            let l = vuelta[0].hypot(vuelta[1]);
            if l <= HOLGURA_CHOQUE {
                continue;
            }
            let normal = [vuelta[0] / l, vuelta[1] / l];
            let falta = [destino[0] - nodos[k].x, destino[1] - nodos[k].y];
            let lado = normal[0] * falta[1] - normal[1] * falta[0];
            if self.rodeo == 0.0 || lado.abs() > 0.25 * falta[0].hypot(falta[1]) {
                self.rodeo = if lado < 0.0 { -1.0 } else { 1.0 };
            }
            let de_lado = [-normal[1] * self.rodeo * largo, normal[0] * self.rodeo * largo];
            mover_pieza(nodos, &pieza, k, de_lado);
            sin_hueco(nodos, &racimos, &pieza, k, CELDA.alto * 0.5 * factor, marco.bordes);
            separados = repasar(nodos, &racimos, &cajas, &pieza, paso, arrastrado, &marco);
        }
        if arrastrado.is_none() {
            self.rodeo = 0.0;
        }
        // el arrastrado que no acabó más cerca de donde lo pone la unión que donde quedó, se queda
        // donde quedó: ese sitio no se alcanza (dentro de otro que no cede, o entre otro y el borde, en
        // una esquina), y el choque lo sacaba cada fotograma por otro punto del borde, ninguno más
        // cerca, y vuelta a empezar: vibraba (Katana, 2026-12-15). Se repasa por si otro se movió
        // hasta allí en este fotograma.
        if let (Some(k), Some(destino), Some(antes)) = (arrastrado, destino, arrastrado.and_then(quedo))
            && self.quedaron.len() == n
        {
            let lejos = |p: [f32; 2]| (p[0] - destino[0]).hypot(p[1] - destino[1]);
            if lejos([nodos[k].x, nodos[k].y]) >= lejos(antes) - HOLGURA_CHOQUE {
                mover_pieza(nodos, &pieza, k, [antes[0] - nodos[k].x, antes[1] - nodos[k].y]);
                separados = repasar(nodos, &racimos, &cajas, &pieza, paso, arrastrado, &marco);
            }
        }
        self.quedaron = nodos.iter().map(|p| [p.x, p.y]).collect();
        separados
    }
}

/// Saca del hueco la pieza del arrastrado `k` por sus celdas (de `medio` de lado), como la unión: al
/// ir hacia donde lo deja la unión, se desliza por el borde del hueco en vez de cortarle una esquina.
fn sin_hueco(nodos: &mut [Nodo], racimos: &[Option<Racimo>], pieza: &[usize], k: usize, medio: f32, bordes: Bordes) {
    let Some(h) = bordes.hueco else { return };
    let mut cajas: Vec<[f32; 4]> = Vec::new();
    for (m, r) in racimos.iter().enumerate() {
        let Some(r) = r.as_ref().filter(|_| pieza[m] == pieza[k]) else {
            continue;
        };
        for c in &r.celdas {
            let (x, y) = (nodos[m].x + c[0], nodos[m].y + c[1]);
            cajas.push([x - medio, y - medio, x + medio, y + medio]);
        }
    }
    let v = bordes.vista.unwrap_or([f32::MIN, f32::MIN, f32::MAX, f32::MAX]);
    let d = fuera_del_hueco(&cajas, v, h, |_| false);
    if d != [0.0, 0.0] {
        mover_pieza(nodos, pieza, k, d);
    }
}

/// La caja `c` de un racimo (respecto de su centro), donde está el nodo `p`.
fn en_mundo(c: [f32; 4], p: Nodo) -> [f32; 4] {
    [p.x + c[0], p.y + c[1], p.x + c[2], p.y + c[3]]
}

/// Las cajas de las burbujas de la pieza `p`, en mundo.
fn cajas_de_pieza(nodos: &[Nodo], cajas: &[Option<[f32; 4]>], pieza: &[usize], p: usize) -> Vec<[f32; 4]> {
    (0..nodos.len())
        .filter(|&m| pieza[m] == p)
        .filter_map(|m| cajas[m].map(|c| en_mundo(c, nodos[m])))
        .collect()
}

/// Las piezas a las que se superpondría la pieza `p` movida `d` (celda a celda, como el choque).
fn solapadas(
    nodos: &[Nodo],
    racimos: &[Option<Racimo>],
    pieza: &[usize],
    p: usize,
    d: [f32; 2],
    paso: f32,
) -> Vec<usize> {
    let mut otras: Vec<usize> = Vec::new();
    for a in (0..nodos.len()).filter(|&a| pieza[a] == p) {
        let Some(ra) = &racimos[a] else { continue };
        let pa = [nodos[a].x + d[0], nodos[a].y + d[1]];
        for b in 0..nodos.len() {
            if pieza[b] == p || otras.contains(&pieza[b]) {
                continue;
            }
            let Some(rb) = &racimos[b] else { continue };
            let pb = [nodos[b].x, nodos[b].y];
            if (pa[0] - pb[0]).hypot(pa[1] - pb[1]) > ra.radio + rb.radio + paso {
                continue;
            }
            let toca = ra.celdas.iter().any(|ca| {
                rb.celdas
                    .iter()
                    .any(|cb| dentro([pa[0] + ca[0] - pb[0] - cb[0], pa[1] + ca[1] - pb[1] - cb[1]], paso))
            });
            if toca {
                otras.push(pieza[b]);
            }
        }
    }
    otras
}

/// Si sacar del hueco la pieza `p` moviéndola `d` la llevaría contra otra que no puede apartarse: la
/// otra, empujada lo mismo, saldría de la vista `v` o entraría en el hueco `h` (un racimo en un
/// pasillo entre el hueco y el borde). Lo que puede apartarse no cuenta: el choque lo empuja.
fn sin_salida(
    nodos: &[Nodo],
    racimos: &[Option<Racimo>],
    pieza: &[usize],
    p: usize,
    d: [f32; 2],
    paso: f32,
    marco: ([f32; 4], [f32; 4]),
) -> bool {
    let (v, h) = marco;
    let cajas: Vec<Option<[f32; 4]>> = racimos.iter().map(|r| r.as_ref().map(|r| r.caja)).collect();
    solapadas(nodos, racimos, pieza, p, d, paso).into_iter().any(|q| {
        cajas_de_pieza(nodos, &cajas, pieza, q).iter().any(|c| {
            let c = [c[0] + d[0], c[1] + d[1], c[2] + d[0], c[3] + d[1]];
            c[0] < v[0] || c[2] > v[2] || c[1] < v[1] || c[3] > v[3] || entra(c, h)
        })
    })
}

/// Los bordes de una llamada a `separar`, y qué piezas estaban ya en el hueco al empezarla.
struct Marco {
    bordes: Bordes,
    en_hueco: Vec<bool>,
}

/// Mueve `d` la pieza del racimo `k`.
fn mover_pieza(nodos: &mut [Nodo], pieza: &[usize], k: usize, d: [f32; 2]) {
    for m in 0..nodos.len() {
        if pieza[m] == pieza[k] {
            nodos[m].x += d[0];
            nodos[m].y += d[1];
        }
    }
}

/// Aparta lo que se superpone y devuelve a la vista lo apartado ([`PASADAS`] veces como mucho).
/// Devuelve si quedaron sin superponerse ni fuera.
fn repasar(
    nodos: &mut [Nodo],
    racimos: &[Option<Racimo>],
    cajas: &[Option<[f32; 4]>],
    pieza: &[usize],
    paso: f32,
    arrastrado: Option<usize>,
    marco: &Marco,
) -> bool {
    let n = nodos.len();
    let mut movidos = vec![false; n];
    let mut acotados = vec![false; n];
    for _ in 0..PASADAS {
        let solapes = apartar(nodos, racimos, pieza, paso, arrastrado, &acotados, &mut movidos);
        let fuera = match marco.bordes.vista {
            Some(v) => acotar(nodos, cajas, pieza, &movidos, v, marco, &mut acotados),
            None => false,
        };
        if !solapes && !fuera {
            return true;
        }
    }
    false
}

/// Si `d` cae dentro del hexágono de apotema `paso` centrado en el origen (con la holgura).
#[inline]
pub(super) fn dentro(d: [f32; 2], paso: f32) -> bool {
    NORMALES
        .iter()
        .all(|n| n[0] * d[0] + n[1] * d[1] < paso - HOLGURA_CHOQUE)
}

/// El margen de la envolvente, en pasos: el vértice del hexágono de `dentro` queda a menos de
/// 1,1547 pasos del centro, así que a más de este margen ningún par puede caer dentro.
const MARGEN_ENVOLVENTE: f32 = 1.25;

/// Si el centro del otro, a `lejos` de `en`, queda fuera de la envolvente, ningún par de celdas
/// puede caer dentro del hexágono de `dentro`: por el triángulo, todo `d` de un par cumple
/// `|d| >= |lejos| - radio_cs - radio_o`, y dentro exige `|d|` menor que la circunradio del
/// hexágono, `(paso - 1e-3) / cos(30°) < paso * 1,1547 < paso * 1,25`. La demostración descuenta
/// el redondeo de f32 al formar `en + c - nodo - q` frente a `en - nodo` (medio ulp de la
/// coordenada, por 0,71): vale mientras ese error sea mucho menor que el margen
/// `paso * (1,25 - 1,1547)`, es decir, con coordenadas por debajo de unas 2^25 unidades de mundo
/// a factor 1 (el límite escala con el paso, y por tanto con el factor). Más lejos, un par justo
/// en un vértice podría rechazarse sin serlo; allí hay que caer al cálculo par a par.
#[inline]
pub(super) fn fuera_de_envolvente(lejos: [f32; 2], radio_cs: f32, radio_o: f32, paso: f32) -> bool {
    let umbral = radio_cs + radio_o + paso * MARGEN_ENVOLVENTE;
    lejos[0] * lejos[0] + lejos[1] * lejos[1] > umbral * umbral
}

/// El rechazo por par de celdas, con su umbral ya calculado una vez: se calcula con
/// `RechazoPar::de(paso)` y cada par se prueba con `RechazoPar::dentro`, que da lo mismo que
/// `dentro` solo, sin mirar las seis caras cuando el par queda lejos.
pub(super) struct RechazoPar {
    paso: f32,
    lejos2: f32,
}

impl RechazoPar {
    pub(super) fn de(paso: f32) -> Self {
        let lejos = MARGEN_ENVOLVENTE * paso;
        RechazoPar {
            paso,
            lejos2: lejos * lejos,
        }
    }

    /// Si las dos celdas de un par, a `d` la una de la otra, se solapan.
    #[inline]
    pub(super) fn dentro(&self, d: [f32; 2]) -> bool {
        d[0] * d[0] + d[1] * d[1] <= self.lejos2 && dentro(d, self.paso)
    }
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
    // `dentro` pide que `d` quede en el hexágono de apotema `paso`, cuyo vértice más lejano está
    // a menos de 1,25 pasos: lo que quede más lejos se descarta sin mirar las seis caras, y el
    // primer `q` que vale sigue siendo el mismo.
    let rechazo = RechazoPar::de(paso);
    let metido = |s: [f32; 2]| {
        pares
            .iter()
            .find(|q| rechazo.dentro([s[0] - q[0], s[1] - q[1]]))
            .copied()
    };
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
        let cuantas: usize = racimos
            .iter()
            .enumerate()
            .map(|(k, rk)| rk.as_ref().filter(|_| pieza[k] == r).map_or(0, |rk| rk.celdas.len()))
            .sum();
        let (mut celdas, mut radio) = (Vec::with_capacity(cuantas), 0.0_f32);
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
    // qué piezas devolvió el borde y cuáles son la del arrastrado, una vez por pasada: buscarlas
    // por pareja repetía el barrido de los `n` racimos en cada par que se solapaba
    let acotada_de: Vec<bool> = cuerpos
        .iter()
        .map(|(r, _, _)| (0..n).any(|k| pieza[k] == *r && acotados[k]))
        .collect();
    let del_arrastrado_de: Vec<bool> = cuerpos
        .iter()
        .map(|(r, _, _)| arrastrado.is_some_and(|a| pieza[a] == *r))
        .collect();
    let rechazo = RechazoPar::de(paso);
    let mut solapes = false;
    for (x, (ra, ca, rad_a)) in cuerpos.iter().enumerate() {
        for (y, (rb, cb, rad_b)) in cuerpos[x + 1..].iter().enumerate() {
            let (pa, pb) = (*ra, *rb);
            let (dx, dy) = (nodos[pb].x - nodos[pa].x, nodos[pb].y - nodos[pa].y);
            let lejos = rad_a + rad_b + paso;
            if dx * dx + dy * dy >= lejos * lejos {
                continue;
            }
            // descarte sin reservar: lo que va de cada celda de la segunda a cada una de la
            // primera, mirado par a par; solo si algún par se solapa se juntan los `pares`
            let solapan = ca.iter().any(|a| {
                cb.iter()
                    .any(|b| rechazo.dentro([dx - (a[0] - b[0]), dy - (a[1] - b[1])]))
            });
            if !solapan {
                continue;
            }
            let pares: Vec<[f32; 2]> = ca
                .iter()
                .flat_map(|a| cb.iter().map(move |b| [a[0] - b[0], a[1] - b[1]]))
                .collect();
            let Some((falta, [ux, uy])) = salida([dx, dy], &pares, paso) else {
                continue;
            };
            // contra una pieza que el borde acaba de devolver cede la otra entera, aunque sea la del
            // arrastrado; si no, la del arrastrado no cede
            let (wa, wb) = match (acotada_de[x], acotada_de[x + 1 + y]) {
                (false, true) => (1.0, 0.0),
                (true, false) => (0.0, 1.0),
                _ if del_arrastrado_de[x] => (CEDE, 1.0 - CEDE),
                _ if del_arrastrado_de[x + 1 + y] => (1.0 - CEDE, CEDE),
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

/// Lo que hay que mover (x, y) la caja `c` (mundo) para que quepa en la vista `v`: hasta el borde
/// por el que asoma; si no cabe, a su centro.
fn hacia_dentro(c: [f32; 4], v: [f32; 4]) -> [f32; 2] {
    let eje = |desde: f32, hasta: f32, v0: f32, v1: f32| {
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
    [eje(c[0], c[2], v[0], v[2]), eje(c[1], c[3], v[1], v[3])]
}

/// Lo que hay que mover (x, y) la caja `c` (mundo) para que quepa en la vista `v`, y con ella las
/// `cajas` de sus burbujas, para que ninguna entre en el hueco `h`: la vista como en
/// [`hacia_dentro`], y si así entran en el hueco, fuera de él ([`fuera_del_hueco`], evitando lo
/// `ocupado`). Sin hueco, lo mismo que [`hacia_dentro`].
fn afuera(
    c: [f32; 4],
    cajas: &[[f32; 4]],
    v: [f32; 4],
    h: Option<[f32; 4]>,
    ocupado: impl Fn([f32; 2]) -> bool,
) -> [f32; 2] {
    let d = hacia_dentro(c, v);
    let Some(h) = h else { return d };
    let movidas: Vec<[f32; 4]> = cajas
        .iter()
        .map(|c| [c[0] + d[0], c[1] + d[1], c[2] + d[0], c[3] + d[1]])
        .collect();
    let m = fuera_del_hueco(&movidas, v, h, |m| ocupado([d[0] + m[0], d[1] + m[1]]));
    [d[0] + m[0], d[1] + m[1]]
}

/// Las piezas que no se arrastran y cuya burbuja asoma por un borde de la vista `v` (o entra en el
/// hueco `h`), hacia dentro:
/// la parte de lo que les falta que toca en `dt` segundos ([`RETIRADA`]), o todo si es poco. Así lo
/// que se suelta contra un borde retrocede hasta que su burbuja cabe. Devuelve si movió alguna.
fn retirar(
    nodos: &mut [Nodo],
    racimos: &[Option<Racimo>],
    pieza: &[usize],
    arrastrado: Option<usize>,
    bordes: Bordes,
    paso: f32,
    dt: f32,
) -> bool {
    let Some(v) = bordes.vista else { return false };
    let h = bordes.hueco;
    let cajas: Vec<Option<[f32; 4]>> = racimos.iter().map(|r| r.as_ref().map(|r| r.caja)).collect();
    let parte = 1.0 - (-RETIRADA * dt.max(0.0)).exp();
    let mut movido = false;
    let mut hechas: Vec<usize> = Vec::new();
    for k in 0..nodos.len() {
        let p = pieza[k];
        if hechas.contains(&p) || arrastrado.is_some_and(|a| pieza[a] == p) {
            continue;
        }
        hechas.push(p);
        // la caja de toda la pieza, en mundo
        let mut caja: Option<[f32; 4]> = None;
        for m in (0..nodos.len()).filter(|&m| pieza[m] == p) {
            if let Some(c) = cajas[m] {
                let (x, y) = (nodos[m].x, nodos[m].y);
                let c = [x + c[0], y + c[1], x + c[2], y + c[3]];
                caja = Some(caja.map_or(c, |a| [a[0].min(c[0]), a[1].min(c[1]), a[2].max(c[2]), a[3].max(c[3])]));
            }
        }
        let Some(caja) = caja else { continue };
        // con hueco, las burbujas una a una, y sin ir contra lo que no puede apartarse si hay otro lado
        let burbujas = if h.is_some() {
            cajas_de_pieza(nodos, &cajas, pieza, p)
        } else {
            Vec::new()
        };
        let falta = afuera(caja, &burbujas, v, h, |d| {
            h.is_some_and(|h| sin_salida(nodos, racimos, pieza, p, d, paso, (v, h)))
        });
        if falta[0] == 0.0 && falta[1] == 0.0 {
            continue;
        }
        let paso = if falta[0].abs().max(falta[1].abs()) <= HOLGURA_BORDE {
            falta
        } else {
            [falta[0] * parte, falta[1] * parte]
        };
        for m in (0..nodos.len()).filter(|&m| pieza[m] == p) {
            nodos[m].x += paso[0];
            nodos[m].y += paso[1];
        }
        movido = true;
    }
    movido
}

/// Devuelve a la vista, con toda su burbuja dentro, los nodos que un choque apartó, con su pieza
/// entera (también el arrastrado, que cede al rodear lo que toca), y marca en `acotados` los que movió
/// más que la holgura. Devuelve si movió alguno.
fn acotar(
    nodos: &mut [Nodo],
    cajas: &[Option<[f32; 4]>],
    pieza: &[usize],
    movidos: &[bool],
    v: [f32; 4],
    marco: &Marco,
    acotados: &mut [bool],
) -> bool {
    let mut movido = false;
    for k in 0..nodos.len() {
        if !movidos[k] {
            continue;
        }
        let Some(c) = cajas[k] else { continue };
        let p = nodos[k];
        // del hueco, solo lo que el choque metió: lo que ya estaba sale poco a poco (`retirar`)
        let h = marco.bordes.hueco.filter(|_| !marco.en_hueco[k]);
        let burbujas = if h.is_some() {
            cajas_de_pieza(nodos, cajas, pieza, pieza[k])
        } else {
            Vec::new()
        };
        let [mx, my] = afuera(
            [p.x + c[0], p.y + c[1], p.x + c[2], p.y + c[3]],
            &burbujas,
            v,
            h,
            |_| false,
        );
        let (x, y) = (p.x + mx, p.y + my);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn nodo(x: f32, y: f32, celdas: u32) -> Nodo {
        Nodo {
            x,
            y,
            radio: super::super::racimo::radio_racimo(celdas),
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

    /// El rechazo por envolvente nunca descarta un par que `dentro` daría por solapado, tampoco
    /// en las direcciones de los vértices del hexágono (a unas 1,1547 pasos del centro), y
    /// `RechazoPar::dentro` da lo mismo que `dentro` solo.
    #[test]
    fn rechazo_envolvente_contra_dentro() {
        let paso = paso();
        let rechazo = RechazoPar::de(paso);
        for k in 0..360 {
            let a = k as f32 * std::f32::consts::TAU / 360.0;
            let dir = [a.cos(), a.sin()];
            for m in [0.9f32, 1.0, 1.1, 1.1547, 1.2, 1.25, 1.3, 1.5, 2.0] {
                let lejos = [dir[0] * m * paso, dir[1] * m * paso];
                assert_eq!(rechazo.dentro(lejos), dentro(lejos, paso), "{k} {m}: {lejos:?}");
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
        assert_eq!(rechazo.dentro(vertice), dentro(vertice, paso));
    }

    #[test]
    fn dos_que_se_superponen_se_apartan_hasta_tocarse() {
        let mut nodos = [nodo(0.0, 0.0, 7), nodo(10.0, 0.0, 7)];
        assert!(ChoqueRacimos::default().separar(&escena(2), &mut nodos, 0, &[], 0.0));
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
        assert!(ChoqueRacimos::default().separar(&escena(2), &mut nodos, 0, &[], 0.0));
        assert_eq!(nodos, antes);
    }

    /// El arrastrado, encima de otro, cede él: el otro no se mueve.
    #[test]
    fn el_arrastrado_cede_y_el_otro_no_se_mueve() {
        let mut nodos = [nodo(0.0, 0.0, 10), nodo(20.0, 5.0, 3)];
        ChoqueRacimos::default().separar(&escena(2), &mut nodos, 1, &[], 0.0);
        assert_eq!((nodos[1].x, nodos[1].y), (20.0, 5.0));
        assert!(sin_superponerse(&nodos));
    }

    /// Arrastrado a través de otro, a cualquier velocidad y de frente o de lado, con la unión
    /// recolocándolo de encaje en encaje: lo rodea. En ningún fotograma se superponen; el otro no se
    /// mueve, y el arrastrado acaba al otro lado, donde lo lleva el ratón.
    #[test]
    fn arrastrado_a_traves_de_otro_lo_rodea() {
        use super::super::union::union_racimos;
        let e = Escena {
            escala: 1.0,
            factor_radio: 1.0,
            cuenta_nodos: 2,
            ancho: 1600,
            alto: 1000,
            ..Escena::default()
        };
        for v in [100.0_f32, 400.0, 1000.0] {
            for y in [0.0, 15.0, 40.0] {
                let mut nodos = [nodo(-300.0, y, 7), nodo(0.0, 0.0, 10)];
                let (mut u, mut c) = (union_racimos(), ChoqueRacimos::default());
                let dt: f32 = 1.0 / 60.0;
                let mut raton: f32 = -300.0;
                let mut t: f32 = 0.0;
                while t < 600.0 / v + 1.0 {
                    raton = (raton + v * dt).min(300.0);
                    (nodos[0].x, nodos[0].y) = (raton, y);
                    u.unir(&e, &mut nodos, 1, false, dt);
                    let piezas = u.piezas(2);
                    c.separar(&e, &mut nodos, 1, &piezas, dt);
                    assert!(sin_superponerse(&nodos), "v {v} y {y} t {t}");
                    t += dt;
                }
                assert_eq!((nodos[1].x, nodos[1].y), (0.0, 0.0), "el otro no se mueve");
                assert!(
                    (nodos[0].x - 300.0).abs() < 1.0,
                    "al otro lado, en el ratón: {}",
                    nodos[0].x
                );
            }
        }
    }

    #[test]
    fn encima_exacto_se_apartan_igual_siempre() {
        let mut a = [nodo(0.0, 0.0, 3), nodo(0.0, 0.0, 3)];
        let mut b = a;
        ChoqueRacimos::default().separar(&escena(2), &mut a, 0, &[], 0.0);
        ChoqueRacimos::default().separar(&escena(2), &mut b, 0, &[], 0.0);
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
            if choque.separar(&escena(6), &mut nodos, 0, &[], 0.0) {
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
            if choque.separar(&e, &mut nodos, 1, &[], 0.0) {
                break;
            }
        }
        let v = vista(&e).expect("hay vista");
        assert!(nodos.iter().all(|p| p.x >= v[0] && p.x <= v[2]));
    }

    /// Una vista de 400 × 300 a escala 1 (mundo de -200 a 200 y de -150 a 150).
    fn con_vista(cuantos: u32) -> Escena {
        Escena {
            ancho: 400,
            alto: 300,
            ..escena(cuantos)
        }
    }

    /// La caja de la burbuja de `p`, en mundo.
    fn burbuja(p: &Nodo) -> [f32; 4] {
        let celdas = centros(p.celdas, CELDA.alto, CELDA.separacion);
        let c = caja_burbuja(&celdas, p.radio, 1.0);
        [p.x + c[0], p.y + c[1], p.x + c[2], p.y + c[3]]
    }

    fn cabe(c: [f32; 4], v: [f32; 4]) -> bool {
        let h = 1e-2;
        c[0] >= v[0] - h && c[1] >= v[1] - h && c[2] <= v[2] + h && c[3] <= v[3] + h
    }

    /// Lo que se suelta contra un borde retrocede poco a poco, sin saltar, hasta que su burbuja (no
    /// solo sus hexágonos) cabe en la vista.
    #[test]
    fn al_soltarlo_contra_el_borde_retrocede_hasta_que_su_burbuja_cabe() {
        let e = con_vista(1);
        let v = vista(&e).expect("hay vista");
        let mut nodos = [nodo(190.0, 0.0, 7)];
        assert!(!cabe(burbuja(&nodos[0]), v));
        let mut choque = ChoqueRacimos::default();
        choque.separar(&e, &mut nodos, 0, &[], 1.0 / 60.0);
        let falta = 190.0 - (v[2] - (burbuja(&nodos[0])[2] - nodos[0].x));
        assert!(
            nodos[0].x < 190.0 && nodos[0].x > 190.0 - falta * 0.5,
            "un paso, no de golpe: {}",
            nodos[0].x
        );
        for _ in 0..60 {
            choque.separar(&e, &mut nodos, 0, &[], 1.0 / 60.0);
        }
        assert!(cabe(burbuja(&nodos[0]), v), "{:?} en {v:?}", burbuja(&nodos[0]));
        // y ahí se queda
        let x = nodos[0].x;
        choque.separar(&e, &mut nodos, 0, &[], 1.0 / 60.0);
        assert_eq!(nodos[0].x, x);
    }

    /// Si `c` entra en el hueco `h`, más que los redondeos.
    fn entra(c: [f32; 4], h: [f32; 4]) -> bool {
        let m = 1e-2;
        c[0] < h[2] - m && c[2] > h[0] + m && c[1] < h[3] - m && c[3] > h[1] + m
    }

    /// Una muesca arriba a la derecha de la vista (como la de una ventana): lo que queda en ella sale,
    /// poco a poco, por el lado más corto, sin salir de la vista; y ahí se queda.
    #[test]
    fn lo_que_queda_en_el_hueco_sale_de_el() {
        let e = Escena {
            hueco: [60.0, -150.0, 200.0, -40.0],
            ..con_vista(2)
        };
        let (v, h) = (vista(&e).expect("hay vista"), e.hueco);
        // uno dentro, más cerca del borde de abajo del hueco; otro, más cerca del de la izquierda
        let mut nodos = [nodo(150.0, -60.0, 3), nodo(75.0, -120.0, 2)];
        assert!(entra(burbuja(&nodos[0]), h) && entra(burbuja(&nodos[1]), h));
        let mut choque = ChoqueRacimos::default();
        for _ in 0..120 {
            choque.separar(&e, &mut nodos, 0, &[0, 1], 1.0 / 60.0);
        }
        for p in &nodos {
            assert!(!entra(burbuja(p), h), "{:?} en el hueco {h:?}", burbuja(p));
            assert!(cabe(burbuja(p), v), "{:?} en {v:?}", burbuja(p));
        }
        assert!(
            nodos[0].y > -60.0 && (nodos[0].x - 150.0).abs() < 1e-3,
            "hacia abajo: {:?}",
            nodos[0]
        );
        assert!(
            nodos[1].x < 75.0 && (nodos[1].y + 120.0).abs() < 1e-3,
            "hacia la izquierda: {:?}",
            nodos[1]
        );
        let antes = nodos;
        choque.separar(&e, &mut nodos, 0, &[0, 1], 1.0 / 60.0);
        assert_eq!(nodos, antes, "y ahí se quedan");
    }

    /// Si la muesca crece hasta lo que había al lado, lo aparta; si no lo toca, nada se mueve.
    #[test]
    fn la_muesca_que_crece_aparta_lo_que_toca() {
        let mut e = Escena {
            hueco: [100.0, -150.0, 200.0, -40.0],
            ..con_vista(1)
        };
        let mut nodos = [nodo(40.0, -100.0, 3)];
        let mut choque = ChoqueRacimos::default();
        choque.separar(&e, &mut nodos, 0, &[], 1.0 / 60.0);
        assert_eq!(nodos[0].x, 40.0, "no lo toca: quieto");
        e.hueco[0] = 30.0;
        for _ in 0..120 {
            choque.separar(&e, &mut nodos, 0, &[], 1.0 / 60.0);
        }
        assert!(!entra(burbuja(&nodos[0]), e.hueco), "{:?}", burbuja(&nodos[0]));
    }

    /// Mientras se arrastra, contra el borde se queda, con la burbuja asomando.
    #[test]
    fn arrastrado_contra_el_borde_no_retrocede() {
        let e = con_vista(1);
        let mut nodos = [nodo(190.0, 0.0, 7)];
        let mut choque = ChoqueRacimos::default();
        for _ in 0..30 {
            choque.separar(&e, &mut nodos, 1, &[], 1.0 / 60.0);
        }
        assert_eq!(nodos[0].x, 190.0);
    }

    /// Lo que aparta un choque vuelve a la vista con toda su burbuja dentro, no solo sus hexágonos.
    #[test]
    fn lo_que_aparta_un_choque_queda_con_su_burbuja_dentro() {
        let e = con_vista(2);
        let v = vista(&e).expect("hay vista");
        // el 1, junto al borde derecho, y el 0, arrastrado encima de él
        let mut nodos = [nodo(120.0, 0.0, 7), nodo(140.0, 0.0, 7)];
        let mut choque = ChoqueRacimos::default();
        choque.separar(&e, &mut nodos, 1, &[], 0.0);
        assert!(cabe(burbuja(&nodos[1]), v), "{:?} en {v:?}", burbuja(&nodos[1]));
    }

    /// Con el ratón quieto donde el arrastrado no cabe (dentro de otro, o entre otro y el borde en una
    /// esquina), se recoloca junto al otro y ahí se queda: no vibra. Antes, el choque lo sacaba cada
    /// fotograma por otro punto del borde del otro, y saltaba entre dos o tres sitios sin parar.
    #[test]
    fn con_el_raton_donde_no_cabe_no_vibra() {
        use super::super::union::union_racimos;
        let e = Escena {
            escala: 1.5,
            ancho: 1280,
            alto: 720,
            ..escena(2)
        };
        let v = vista(&e).expect("hay vista");
        // el 0, contra la esquina de arriba a la derecha (el borde lo devuelve) o en medio
        let mut en_la_esquina = [nodo(v[2], v[1], 7)];
        let mut choque = ChoqueRacimos::default();
        for _ in 0..120 {
            choque.separar(&escena_de(&e, 1), &mut en_la_esquina, 0, &[], 1.0 / 60.0);
        }
        for a in [[en_la_esquina[0].x, en_la_esquina[0].y], [0.0, 0.0]] {
            for i in -4..=4 {
                for j in -4..=4 {
                    let raton = [a[0] + i as f32 * 10.0, a[1] + j as f32 * 10.0];
                    let inicio = [a[0] - 120.0, a[1] + 60.0];
                    let mut nodos = [nodo(a[0], a[1], 7), nodo(inicio[0], inicio[1], 7)];
                    let (mut u, mut c) = (union_racimos(), ChoqueRacimos::default());
                    let mut sitios = Vec::new();
                    for f in 0..240 {
                        // el ratón llega en 2 s y se queda; el visor lo lleva sin salir de la vista
                        let t = (f as f32 / 120.0).min(1.0);
                        let r = nodos[1].radio * 0.7;
                        nodos[1].x = (inicio[0] + (raton[0] - inicio[0]) * t).clamp(v[0] + r, v[2] - r);
                        nodos[1].y = (inicio[1] + (raton[1] - inicio[1]) * t).clamp(v[1] + r, v[3] - r);
                        u.unir(&e, &mut nodos, 2, false, 1.0 / 60.0);
                        let piezas = u.piezas(2);
                        c.separar(&e, &mut nodos, 2, &piezas, 1.0 / 60.0);
                        if f >= 180 {
                            sitios.push([nodos[1].x, nodos[1].y]);
                        }
                    }
                    let quieto = sitios
                        .windows(2)
                        .all(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]) <= 1e-2);
                    assert!(
                        quieto,
                        "vibra con el 0 en {a:?} y el ratón en {raton:?}: {:?}",
                        &sitios[..4]
                    );
                    assert!(sin_superponerse(&nodos), "con el ratón en {raton:?}");
                }
            }
        }
    }

    fn escena_de(e: &Escena, cuantos: u32) -> Escena {
        Escena {
            cuenta_nodos: cuantos,
            ..*e
        }
    }
}
