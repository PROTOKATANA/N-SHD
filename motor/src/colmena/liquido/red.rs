//! La red de canales de la colmena: qué tubos dibuja el líquido, y entre qué puntos.
//!
//! Los nodos de la red son las piezas: cada pieza es una burbuja, y todos sus canales salen de su
//! centro, así que los que llegan a una pieza no se cruzan entre sí. Un tramo recto entre dos piezas
//! vale si no roza ninguna burbuja ajena (`Piezas::libre`). Cada enlace va de su pieza a la otra por
//! el camino más corto de tramos que valen: si el recto roza una burbuja, el camino pasa por dentro
//! de ella, sean cuantas sean y en cualquier orden. Lo que se dibuja es la unión de los caminos,
//! cada tramo una vez: dos enlaces que van por el mismo sitio comparten el canal.
//!
//! El hueco de la escena (la muesca de una ventana) no lo cruza ningún tramo, a un tubo y su
//! separación de él. Si un enlace no tiene camino entre las piezas sin cruzarlo, lo rodea por sus
//! esquinas (puntos de paso, un disco del grosor del tubo): el canal se dobla. Cuando el hueco no
//! estorba, los canales son los de siempre (Katana, 2026-12-16).
//!
//! Con el shader, que une los tubos sin fundirlos (`nucleo/colmena/pasada_liquido`), es lo que
//! evita los canales fundidos a medias, con agujeros, o más anchos. Sustituye a las reglas sueltas
//! de antes (un puente por pareja, ancla común, absorción, canal único), que cubrían cada una un
//! caso (Katana, 2026-11-26).

use super::super::puente::{LiquidoGpu, Nodo};
use super::super::racimo::MAX_RACIMOS;
use super::super::racimo::{ANCHO, CELDA, centros};
use super::{FORMA, MAX_NODOS, mayor, menor};

/// Lo que se ensancha la burbuja sobre sus celdas pegadas y su anillo, en mundo: más que lo que
/// abulta, en las muescas entre las puntas de las celdas del borde, la unión suave de sus celdas en
/// el shader. Con ella, la burbuja no sale de la vista, y un canal no pasa sin absorberse por una
/// burbuja que apenas toca.
pub const HOLGURA_BURBUJA: f32 = 2.0;

/// Distancia de `p` al segmento de `a` a `b`, y dónde cae en él (0 en `a`, 1 en `b`).
pub(super) fn al_segmento(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> (f32, f32) {
    let ab = [b[0] - a[0], b[1] - a[1]];
    let ap = [p[0] - a[0], p[1] - a[1]];
    let largo = ab[0] * ab[0] + ab[1] * ab[1];
    let t = if largo > 1e-12 {
        ((ap[0] * ab[0] + ap[1] * ab[1]) / largo).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let d = [ap[0] - ab[0] * t, ap[1] - ab[1] * t];
    ((d[0] * d[0] + d[1] * d[1]).sqrt(), t)
}

fn distancia(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

/// Distancia con signo de `q` a un hexágono con la punta arriba de apotema `a`, centrado en el
/// origen: negativa dentro.
pub(super) fn hexagono(q: [f32; 2], a: f32) -> f32 {
    // la del hexágono con los lados de arriba y abajo planos, con x e y cambiadas
    let (kx, ky) = (-ANCHO, 0.5);
    let mut p = [q[1].abs(), q[0].abs()];
    let d = 2.0 * menor(kx * p[0] + ky * p[1], 0.0);
    p = [p[0] - d * kx, p[1] - d * ky];
    let lado = a / (2.0 * ANCHO);
    p = [p[0] - p[0].clamp(-lado, lado), p[1] - a];
    (p[0] * p[0] + p[1] * p[1]).sqrt() * p[1].signum()
}

/// La burbuja de un racimo, aproximada en la CPU: sus celdas, pegadas a sus vecinas, como
/// hexágonos ensanchados por `borde`; un nodo sin racimo, el círculo de su gota del líquido.
pub(super) struct Burbuja {
    pub centro: [f32; 2],
    celdas: Vec<[f32; 2]>,
    /// La apotema de cada celda; 0, un círculo de radio `borde`.
    apotema: f32,
    borde: f32,
    /// Lo que cubre todo desde el centro: para descartarla deprisa.
    pub cubre: f32,
}

impl Burbuja {
    /// La del nodo `i` de `n`, con el factor de la cámara.
    pub fn de(i: usize, p: &Nodo, factor: f32, formas: &mut Vec<(u32, Vec<[f32; 2]>)>) -> Self {
        let radio = p.radio * factor;
        let centro = [p.x, p.y];
        // sin racimo (o de los que no caben en el cbuffer de los racimos), el círculo de su gota
        if p.celdas == 0 || i >= MAX_RACIMOS {
            let r = radio * FORMA.gota + HOLGURA_BURBUJA * factor;
            return Burbuja {
                centro,
                celdas: vec![centro],
                apotema: 0.0,
                borde: r,
                cubre: r,
            };
        }
        let sitio = match formas.iter().position(|(c, _)| *c == p.celdas) {
            Some(s) => s,
            None => {
                formas.push((p.celdas, centros(p.celdas, CELDA.alto, CELDA.separacion)));
                formas.len() - 1
            }
        };
        let celdas: Vec<[f32; 2]> = formas[sitio]
            .1
            .iter()
            .map(|c| [p.x + c[0] * factor, p.y + c[1] * factor])
            .collect();
        let apotema = (CELDA.alto * ANCHO + CELDA.separacion) * 0.5 * factor;
        let borde = super::borde_burbuja(p.radio, factor);
        let lejos = celdas.iter().fold(0.0, |m, c| mayor(m, distancia(*c, centro)));
        Burbuja {
            centro,
            celdas,
            apotema,
            borde,
            cubre: lejos + apotema / ANCHO + borde,
        }
    }

    /// Si `p` cae dentro de la burbuja: lo mismo que `a_punto(p) < 0`, con un descarte por lo
    /// que cubre. Fuera de eso más un margen, la distancia de cada celda pasa de lo que la separa
    /// del centro menos lo que la burbuja cubre desde él, así que es positiva; el margen cubre el
    /// redondeo de `f32` al formar `d`, `q` y `cubre`, que crece con lo que cubre la burbuja.
    pub fn contiene(&self, p: [f32; 2]) -> bool {
        let d = [p[0] - self.centro[0], p[1] - self.centro[1]];
        let lejos = self.cubre * 1.001 + 0.1;
        if d[0] * d[0] + d[1] * d[1] > lejos * lejos {
            return false;
        }
        self.a_punto(p) < 0.0
    }

    /// Distancia con signo de `p` a la burbuja.
    pub fn a_punto(&self, p: [f32; 2]) -> f32 {
        self.celdas.iter().fold(f32::MAX, |m, c| {
            let q = [p[0] - c[0], p[1] - c[1]];
            let d = if self.apotema > 0.0 {
                hexagono(q, self.apotema)
            } else {
                (q[0] * q[0] + q[1] * q[1]).sqrt()
            };
            menor(m, d - self.borde)
        })
    }

    /// Distancia con signo del segmento de `a` a `b` a la burbuja: la de sus extremos, la del punto
    /// del segmento más cerca de cada celda y la de cada esquina de cada celda al segmento (lo más
    /// cerca de un polígono convexo a una recta es una esquina).
    pub fn a_segmento(&self, a: [f32; 2], b: [f32; 2]) -> f32 {
        let mut d = menor(self.a_punto(a), self.a_punto(b));
        for c in &self.celdas {
            let (_, t) = al_segmento(*c, a, b);
            let q = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            d = menor(d, self.a_punto(q));
            if self.apotema > 0.0 {
                let punta = self.apotema / ANCHO;
                for k in 0..6 {
                    let ang = (30.0 + 60.0 * k as f32).to_radians();
                    let v = [c[0] + punta * ang.cos(), c[1] + punta * ang.sin()];
                    d = menor(d, al_segmento(v, a, b).0 - self.borde);
                }
            }
        }
        d
    }
}

/// Una pieza: sus racimos, su centro (el de masa de sus celdas) y su burbuja, la de sus racimos.
struct Pieza {
    id: u32,
    racimos: Vec<usize>,
    centro: [f32; 2],
    burbujas: Vec<Burbuja>,
    /// Lo que cubre su burbuja desde su centro.
    cubre: f32,
}

/// Las piezas de la escena, y qué tramos rectos entre ellas valen.
pub(super) struct Piezas {
    piezas: Vec<Pieza>,
    /// Lo cerca que puede pasar el eje de un tramo de una burbuja ajena sin rozarla: el radio del
    /// tubo.
    alcance: f32,
    /// Lo que se sabe de cada tramo: 0, sin mirar; 1, vale; 2, roza una burbuja.
    libres: Vec<u8>,
    /// Lo mismo con el hueco: 0, sin mirar; 1, no lo cruza; 2, lo cruza.
    cruzan: Vec<u8>,
    /// Por donde no pasa el eje de ningún tramo: el hueco de la escena, ensanchado lo que mide el
    /// tubo y su separación ([`HOLGURA_BURBUJA`]). Sin hueco, nada.
    vedado: Option<[f32; 4]>,
    /// Los puntos de paso: las esquinas de lo vedado que caen en la vista. Van detrás de las piezas
    /// (la pieza `cuantas() + k` es el punto `k`), y un camino solo pasa por ellos si sin ellos no
    /// hay ninguno ([`Piezas::camino`]).
    pasos: Vec<[f32; 2]>,
}

impl Piezas {
    /// Las de los nodos `n` (con su pieza en `pieza`), en el orden en que aparece su primer racimo.
    pub fn de(n: &[Nodo], pieza: &[u32], factor: f32, hueco: Option<[f32; 4]>, vista: Option<[f32; 4]>) -> Self {
        let mut formas = Vec::new();
        let mut piezas: Vec<Pieza> = Vec::new();
        for (i, p) in n.iter().enumerate() {
            let b = Burbuja::de(i, p, factor, &mut formas);
            match piezas.iter_mut().find(|q| q.id == pieza[i]) {
                Some(q) => {
                    q.racimos.push(i);
                    q.burbujas.push(b);
                }
                None => piezas.push(Pieza {
                    id: pieza[i],
                    racimos: vec![i],
                    centro: [0.0; 2],
                    burbujas: vec![b],
                    cubre: 0.0,
                }),
            }
        }
        let alcance = FORMA.cuello * FORMA.enlace * factor;
        let margen = alcance + HOLGURA_BURBUJA * factor;
        let vedado = hueco.map(|h| [h[0] - margen, h[1] - margen, h[2] + margen, h[3] + margen]);
        let en_vedado = |c: [f32; 2]| vedado.is_some_and(|z| c[0] > z[0] && c[0] < z[2] && c[1] > z[1] && c[1] < z[3]);
        for q in &mut piezas {
            let peso = |i: usize| n[i].celdas.max(1) as f32;
            let total: f32 = q.racimos.iter().map(|&i| peso(i)).sum();
            q.centro = q.racimos.iter().fold([0.0, 0.0], |m, &i| {
                [m[0] + n[i].x * peso(i) / total, m[1] + n[i].y * peso(i) / total]
            });
            // una pieza en L alrededor de la esquina del hueco puede tener el centro dentro: sus canales
            // saldrían de él. Entonces, del de su racimo más cerca
            if en_vedado(q.centro) {
                let c = q.centro;
                q.centro = q
                    .racimos
                    .iter()
                    .map(|&i| [n[i].x, n[i].y])
                    .min_by(|a, b| distancia(*a, c).total_cmp(&distancia(*b, c)))
                    .unwrap_or(c);
            }
            q.cubre = q
                .burbujas
                .iter()
                .fold(0.0, |m, b| mayor(m, distancia(q.centro, b.centro) + b.cubre));
        }
        let pasos: Vec<[f32; 2]> = vedado.map_or(Vec::new(), |z| {
            [[z[0], z[1]], [z[2], z[1]], [z[2], z[3]], [z[0], z[3]]]
                .into_iter()
                .filter(|e| vista.is_none_or(|v| e[0] > v[0] && e[0] < v[2] && e[1] > v[1] && e[1] < v[3]))
                .collect()
        });
        let todos = piezas.len() + pasos.len();
        Piezas {
            piezas,
            alcance,
            libres: vec![0; todos * todos],
            cruzan: vec![0; todos * todos],
            vedado,
            pasos,
        }
    }

    /// Las piezas y los puntos de paso.
    fn todos(&self) -> usize {
        self.piezas.len() + self.pasos.len()
    }

    /// El centro de la pieza `p`, o el punto de paso si `p` va detrás de las piezas.
    fn centro(&self, p: usize) -> [f32; 2] {
        self.piezas
            .get(p)
            .map_or_else(|| self.pasos[p - self.piezas.len()], |q| q.centro)
    }

    pub fn cuantas(&self) -> usize {
        self.piezas.len()
    }

    /// La pieza de número `id`.
    pub fn indice(&self, id: u32) -> Option<usize> {
        self.piezas.iter().position(|q| q.id == id)
    }

    /// Si el tramo recto del centro de `p` al de `q` no roza ninguna burbuja ajena: ninguna queda a
    /// menos del radio del tubo de su eje. Solo cuenta lo que se ve del tramo: de donde sale de la
    /// burbuja de `p` a donde entra en la de `q` (`fuera`). Dentro de ellas el tubo se funde con su
    /// burbuja; contado entero, un racimo pegado a otra pieza sin unirse a ella tenía su centro a
    /// menos de un tubo de la burbuja de la otra, ningún tramo suyo valía, y sus canales daban la
    /// vuelta por medio de la colmena (Katana, 2026-12-15).
    /// Con `con_hueco`, además, si no cruza lo vedado alrededor del hueco.
    pub fn libre(&mut self, p: usize, q: usize, con_hueco: bool) -> bool {
        !(self.roza(p, q) || (con_hueco && self.cruza_vedado(p, q)))
    }

    /// Lo que cuenta de un tramo: entre dos piezas, lo que se ve de él (`fuera`); de un punto de paso,
    /// el tramo entero (no tiene burbuja).
    fn tramo(&self, p: usize, q: usize) -> ([f32; 2], [f32; 2]) {
        let cuantas = self.piezas.len();
        if p < cuantas && q < cuantas {
            self.fuera(p, q)
        } else {
            (self.centro(p), self.centro(q))
        }
    }

    /// Si el tramo de `p` a `q` roza una burbuja ajena. Una cuya burbuja llega a un punto de paso del
    /// tramo no cuenta: está pegada a la esquina del hueco, y con ella ningún rodeo valdría.
    fn roza(&mut self, p: usize, q: usize) -> bool {
        let k = p.min(q) * self.todos() + p.max(q);
        if self.libres[k] == 0 {
            let (a, b) = self.tramo(p, q);
            let cuantas = self.piezas.len();
            let pasos: Vec<[f32; 2]> = [p, q]
                .into_iter()
                .filter(|&x| x >= cuantas)
                .map(|x| self.centro(x))
                .collect();
            let roza = self.piezas.iter().enumerate().any(|(r, pr)| {
                r != p
                    && r != q
                    && al_segmento(pr.centro, a, b).0 - pr.cubre <= self.alcance
                    && pr.burbujas.iter().any(|bu| bu.a_segmento(a, b) <= self.alcance)
                    && !pasos
                        .iter()
                        .any(|w| pr.burbujas.iter().any(|bu| bu.a_punto(*w) <= self.alcance))
            });
            self.libres[k] = if roza { 2 } else { 1 };
        }
        self.libres[k] == 2
    }

    /// Si el tramo de `p` a `q` cruza lo vedado alrededor del hueco. Sin hueco, no.
    fn cruza_vedado(&mut self, p: usize, q: usize) -> bool {
        let Some(z) = self.vedado else { return false };
        let k = p.min(q) * self.todos() + p.max(q);
        if self.cruzan[k] == 0 {
            let (a, b) = self.tramo(p, q);
            self.cruzan[k] = if cruza(a, b, z) { 2 } else { 1 };
        }
        self.cruzan[k] == 2
    }

    /// Lo que se ve del tramo recto del centro de `p` al de `q`: de donde sale de la burbuja de `p` a
    /// donde entra en la de `q`, a pasos de medio tubo (una burbuja de varios racimos no es
    /// convexa). Si las burbujas lo cubren entero, nada: un punto, el del medio.
    fn fuera(&self, p: usize, q: usize) -> ([f32; 2], [f32; 2]) {
        let (a, b) = (self.piezas[p].centro, self.piezas[q].centro);
        let en = |t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
        let dentro = |r: usize, t: f32| self.piezas[r].burbujas.iter().any(|bu| bu.contiene(en(t)));
        let pasos = (distancia(a, b) / mayor(self.alcance * 0.5, 1e-3))
            .ceil()
            .clamp(1.0, 4096.0) as usize;
        let t = |i: usize| i as f32 / pasos as f32;
        let desde = (0..=pasos).find(|&i| !dentro(p, t(i))).unwrap_or(pasos);
        let hasta = (0..=pasos).rev().find(|&i| !dentro(q, t(i))).unwrap_or(0);
        if desde > hasta {
            let medio = en((t(desde) + t(hasta)) * 0.5);
            return (medio, medio);
        }
        (en(t(desde)), en(t(hasta)))
    }

    /// El camino más corto de tramos libres de `origen` a `destino`, de pieza en pieza, o `None` si
    /// no hay. Es A*, con la distancia en línea recta hasta el destino, que nunca pasa de lo que
    /// falta: sale el más corto. Cada tramo se mira (`libre`) solo cuando le toca salir de la cola, y
    /// no al ponerlo en ella: casi todos los caminos son rectos o casi, y así se miran unos pocos
    /// tramos y no todos. Los empates, al de menor índice: el mismo camino en cada fotograma.
    /// Con `con_hueco`, sin cruzar lo vedado alrededor del hueco; con `con_pasos`, también por los
    /// puntos de paso.
    pub fn camino(&mut self, origen: usize, destino: usize, con_hueco: bool, con_pasos: bool) -> Option<Vec<usize>> {
        use std::cmp::Reverse;
        use std::collections::BinaryHeap;
        const NINGUNA: usize = usize::MAX;
        let n = if con_pasos { self.todos() } else { self.piezas.len() };
        let fin = self.centro(destino);
        let falta = |c: [f32; 2]| distancia(c, fin);
        let mut antes = vec![NINGUNA; n];
        let mut hecha = vec![false; n];
        // (lo que mide el camino con lo que falta, lo andado, la pieza, de dónde viene); las
        // distancias, positivas, se ordenan igual que sus bits
        let mut cola = BinaryHeap::new();
        cola.push(Reverse((falta(self.centro(origen)).to_bits(), 0_u32, origen, NINGUNA)));
        while let Some(Reverse((_, andado, q, de))) = cola.pop() {
            if hecha[q] || (de != NINGUNA && !self.libre(de, q, con_hueco)) {
                continue;
            }
            hecha[q] = true;
            antes[q] = de;
            if q == destino {
                let mut camino = vec![q];
                let mut x = q;
                while antes[x] != NINGUNA {
                    x = antes[x];
                    camino.push(x);
                }
                camino.reverse();
                return Some(camino);
            }
            let andado = f32::from_bits(andado);
            let cq = self.centro(q);
            for (r, &hecho) in hecha.iter().enumerate() {
                if !hecho {
                    let cr = self.centro(r);
                    let g = andado + distancia(cq, cr);
                    cola.push(Reverse(((g + falta(cr)).to_bits(), g.to_bits(), r, q)));
                }
            }
        }
        None
    }
}

/// Los tramos de la red: parejas de piezas (por su índice en `Piezas`, o un punto de paso detrás de
/// ellas), cada una una vez, en el orden en que las usa el primer enlace que pasa por ellas.
/// `enlaces`, parejas de piezas distintas. Cada enlace va por su camino de siempre (el más corto de
/// tramos libres; sin ninguno, piezas amontonadas, recto) si no cruza el hueco: sin hueco que estorbe,
/// los canales son los de siempre. Si lo cruza, por las piezas sin cruzarlo, o si no, por los puntos
/// de paso, rodeándolo. Con cada tramo, el enlace que lo usó primero (para el
/// color de sus puntos de paso).
pub(super) fn tramos(piezas: &mut Piezas, enlaces: &[[usize; 2]]) -> Vec<([usize; 2], [usize; 2])> {
    let mut tramos: Vec<([usize; 2], [usize; 2])> = Vec::new();
    for &[a, b] in enlaces {
        // el de siempre, sin mirar el hueco; si no lo cruza, ese: una muesca que no estorba no cambia
        // nada. Si lo cruza, entre las piezas sin cruzarlo, o si no, por los puntos de paso
        let siempre = piezas.camino(a, b, false, false).unwrap_or_else(|| vec![a, b]);
        let camino = if !siempre.windows(2).any(|w| piezas.cruza_vedado(w[0], w[1])) {
            siempre
        } else {
            piezas
                .camino(a, b, true, false)
                .or_else(|| {
                    (!piezas.pasos.is_empty())
                        .then(|| piezas.camino(a, b, true, true))
                        .flatten()
                })
                .unwrap_or(siempre)
        };
        for w in camino.windows(2) {
            if !tramos.iter().any(|(t, _)| *t == [w[0], w[1]] || *t == [w[1], w[0]]) {
                tramos.push(([w[0], w[1]], [a, b]));
            }
        }
    }
    tramos
}

/// Si el segmento de `a` a `b` entra en la caja `z` (x0, y0, x1, y1): por dentro, no por su borde ni
/// sus esquinas, salvo redondeos (Liang-Barsky).
pub(super) fn cruza(a: [f32; 2], b: [f32; 2], z: [f32; 4]) -> bool {
    // el borde: 1e-3, o lo que miden unos redondeos de f32 donde está, si es más (lejos del origen)
    let lejos = [a[0], a[1], b[0], b[1], z[0], z[1], z[2], z[3]]
        .iter()
        .fold(0.0_f32, |m, x| mayor(m, x.abs()));
    let borde = mayor(1e-3, lejos * 1e-6);
    let z = [z[0] + borde, z[1] + borde, z[2] - borde, z[3] - borde];
    if z[2] <= z[0] || z[3] <= z[1] {
        return false;
    }
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    for (p, q) in [
        (-d[0], a[0] - z[0]),
        (d[0], z[2] - a[0]),
        (-d[1], a[1] - z[1]),
        (d[1], z[3] - a[1]),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return false;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = mayor(t0, r);
            } else {
                t1 = menor(t1, r);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// Los puntos de paso son piezas de un punto, con números a partir de este (ver [`PIEZA_JUNTA`]).
const PIEZA_PASO: u32 = 15_000_000;

/// Si el número de pieza `w` (el de `nodos.w`) es el de un punto de paso.
pub(super) fn es_paso(w: f32) -> bool {
    w >= PIEZA_PASO as f32 && w < PIEZA_JUNTA as f32
}

/// Rellena los tubos del líquido: la red de los `aristas` de los nodos `n` (sus piezas, en
/// `l.nodos[i][3]`), con cada pieza en su centro. Una pieza de un racimo es ese racimo; la de varios,
/// un ancla detrás de los nodos, en su centro, con su número, el color medio de sus racimos (por sus
/// celdas) y la gota mayor (la del cuello). El ancla no es una gota: el líquido no la pinta, solo
/// funde su cuello con la burbuja de su pieza (`colores.a < 0`). Sin sitio, el primero de sus
/// racimos. Devuelve los tubos, de índice a índice de `l.nodos`.
pub(super) fn tender(
    n: &[Nodo],
    aristas: &[u32],
    factor: f32,
    hueco: Option<[f32; 4]>,
    vista: Option<[f32; 4]>,
    l: &mut LiquidoGpu,
) -> Vec<(u32, u32)> {
    let nn = n.len();
    let pieza: Vec<u32> = (0..nn).map(|i| l.nodos[i][3] as u32).collect();
    let mut piezas = Piezas::de(n, &pieza, factor, hueco, vista);
    let mut enlaces: Vec<[usize; 2]> = Vec::new();
    for par in aristas.chunks_exact(2) {
        let (a, b) = (par[0] as usize, par[1] as usize);
        if a >= nn || b >= nn || pieza[a] == pieza[b] {
            continue;
        }
        let (Some(pa), Some(pb)) = (piezas.indice(pieza[a]), piezas.indice(pieza[b])) else {
            continue;
        };
        if !enlaces.contains(&[pa, pb]) && !enlaces.contains(&[pb, pa]) {
            enlaces.push([pa, pb]);
        }
    }
    let tramos = tramos(&mut piezas, &enlaces);
    // el punto de cada pieza en la red: su racimo o su ancla, la primera vez que hace falta
    let mut punto: Vec<Option<u32>> = vec![None; piezas.todos()];
    let mut anclas = nn;
    let mut punto_de = |p: usize, enlace: [usize; 2], l: &mut LiquidoGpu| -> u32 {
        if let Some(k) = punto[p] {
            return k;
        }
        // un punto de paso: un disco del radio del tubo (sin gota, como una junta), para que el canal
        // doble sin engordar, con el color medio de los extremos del enlace que lo usó primero. Sin
        // sitio, el extremo de ese enlace más cerca
        if p >= piezas.cuantas() {
            let paso = piezas.centro(p);
            let [ra, rb] = enlace.map(|e| piezas.piezas[e].racimos[0]);
            let k = if anclas < MAX_NODOS {
                let (ca, cb) = (l.colores[ra], l.colores[rb]);
                l.nodos[anclas] = [
                    paso[0],
                    paso[1],
                    FORMA.cuello * FORMA.enlace * factor / FORMA.gota,
                    (PIEZA_PASO + (p - piezas.cuantas()) as u32) as f32,
                ];
                l.colores[anclas] = [(ca[0] + cb[0]) * 0.5, (ca[1] + cb[1]) * 0.5, (ca[2] + cb[2]) * 0.5, 0.0];
                anclas += 1;
                (anclas - 1) as u32
            } else if distancia(paso, piezas.centro(enlace[0])) <= distancia(paso, piezas.centro(enlace[1])) {
                ra as u32
            } else {
                rb as u32
            };
            punto[p] = Some(k);
            return k;
        }
        let q = &piezas.piezas[p];
        let k = if q.racimos.len() == 1 || anclas >= MAX_NODOS {
            q.racimos[0] as u32
        } else {
            let total: f32 = q.racimos.iter().map(|&i| n[i].celdas.max(1) as f32).sum();
            let mut color = [0.0, 0.0, 0.0, -1.0];
            let mut gota: f32 = 0.0;
            for &i in &q.racimos {
                let w = n[i].celdas.max(1) as f32 / total;
                for (c, d) in color.iter_mut().zip(&l.colores[i]).take(3) {
                    *c += d * w;
                }
                gota = mayor(gota, l.nodos[i][2]);
            }
            l.nodos[anclas] = [q.centro[0], q.centro[1], gota, q.id as f32];
            l.colores[anclas] = color;
            anclas += 1;
            (anclas - 1) as u32
        };
        punto[p] = Some(k);
        k
    };
    // un punto de paso sin sitio es el extremo de su enlace más cerca: ese tubo, de un punto a sí
    // mismo, sobra
    let tubos: Vec<(u32, u32)> = tramos
        .into_iter()
        .map(|([a, b], enlace)| (punto_de(a, enlace, l), punto_de(b, enlace, l)))
        .filter(|(a, b)| a != b)
        .collect();
    cruzar(tubos, anclas, factor, l)
}

/// El radio de una junta, en radios del enlace: con él, lo que mide su disco y lo que se funden con
/// él los tubos que llegan (la gota y el cuello de un nodo sin racimo).
pub const JUNTA: f32 = 0.4;

/// Las juntas son piezas de un punto, con números a partir de este: ninguno es el de una pieza
/// (los de las piezas son índices de nodo, o los que da quien integra, mucho menores), y caben
/// exactos en el `f32` de `nodos.w` (hasta 2²⁴).
const PIEZA_JUNTA: u32 = 16_000_000;

/// Donde se cortan los segmentos de `a` a `b` y de `c` a `d`, por dentro de los dos (sin sus
/// extremos): lo que va de `a` a `b` y de `c` a `d`, de 0 a 1. Paralelos, ninguno.
pub(super) fn corte(a: [f32; 2], b: [f32; 2], c: [f32; 2], d: [f32; 2]) -> Option<(f32, f32)> {
    let cruz = |u: [f32; 2], v: [f32; 2]| u[0] * v[1] - u[1] * v[0];
    let (r, s) = ([b[0] - a[0], b[1] - a[1]], [d[0] - c[0], d[1] - c[1]]);
    let den = cruz(r, s);
    if den.abs() <= 1e-6 * (distancia(a, b) * distancia(c, d)) {
        return None;
    }
    let ac = [c[0] - a[0], c[1] - a[1]];
    let (t, u) = (cruz(ac, s) / den, cruz(ac, r) / den);
    const BORDE: f32 = 1e-4;
    let dentro = |x: f32| x > BORDE && x < 1.0 - BORDE;
    (dentro(t) && dentro(u)).then_some((t, u))
}

/// Donde dos canales se cruzan, una junta: un nodo de la red en el cruce, en el que acaban los
/// cuatro tramos, que se funden con ella como con un nodo sin racimo. Así dos canales que se cruzan
/// se unen, y dos que no se tocan no se funden (Katana, 2026-11-26). La red queda plana: ningún tubo
/// cruza otro salvo en una junta o en un extremo que comparten. La junta va detrás de las anclas,
/// sin gota (`colores.a = 0`: su disco), con el color medio de los dos canales en el cruce. Sin
/// sitio, se cruzan sin junta. `tubos`, de índice a índice de `l.nodos`; `anclas`, el primer sitio
/// libre detrás de los nodos.
fn cruzar(tubos: Vec<(u32, u32)>, anclas: usize, factor: f32, l: &mut LiquidoGpu) -> Vec<(u32, u32)> {
    let punto = |k: u32| [l.nodos[k as usize][0], l.nodos[k as usize][1]];
    let color = |k: u32, otro: u32, t: f32| {
        let (a, b) = (l.colores[k as usize], l.colores[otro as usize]);
        [
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
        ]
    };
    // los cortes de cada tubo (dónde y con qué junta) y las juntas, con su sitio en el cbuffer
    let mut cortes: Vec<Vec<(f32, u32)>> = vec![Vec::new(); tubos.len()];
    let mut juntas: Vec<([f32; 4], [f32; 4])> = Vec::new();
    for (i, &(a, b)) in tubos.iter().enumerate() {
        for (j, &(c, d)) in tubos.iter().enumerate().skip(i + 1) {
            if a == c || a == d || b == c || b == d || anclas + juntas.len() >= MAX_NODOS {
                continue;
            }
            let Some((t, u)) = corte(punto(a), punto(b), punto(c), punto(d)) else {
                continue;
            };
            let (pa, pb) = (punto(a), punto(b));
            let x = [pa[0] + (pb[0] - pa[0]) * t, pa[1] + (pb[1] - pa[1]) * t];
            let (c1, c2) = (color(a, b, t), color(c, d, u));
            let k = (anclas + juntas.len()) as u32;
            juntas.push((
                [
                    x[0],
                    x[1],
                    JUNTA * FORMA.enlace * factor,
                    (PIEZA_JUNTA + juntas.len() as u32) as f32,
                ],
                [(c1[0] + c2[0]) * 0.5, (c1[1] + c2[1]) * 0.5, (c1[2] + c2[2]) * 0.5, 0.0],
            ));
            cortes[i].push((t, k));
            cortes[j].push((u, k));
        }
    }
    for (k, (nodo, color)) in juntas.into_iter().enumerate() {
        l.nodos[anclas + k] = nodo;
        l.colores[anclas + k] = color;
    }
    // cada tubo, partido en sus juntas por orden
    let mut salida = Vec::with_capacity(tubos.len());
    for ((a, b), mut cs) in tubos.into_iter().zip(cortes) {
        cs.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut desde = a;
        for (_, k) in cs {
            salida.push((desde, k));
            desde = k;
        }
        salida.push((desde, b));
    }
    salida
}
