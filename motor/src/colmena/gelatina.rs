//! La gelatina de cada racimo (Katana, 2026-12-06): un cuerpo blando que se aplasta al chocar,
//! tiembla al moverlo y en reposo vuelve exacto a su forma. Sustituye a la gota de partículas
//! (Position Based Fluids, heredada del vórtice de nodos): 4.096 partículas por racimo para una forma
//! que se deforma y vuelve, con su borde reconstruido de una densidad, y un fluido que al chocar se
//! desordenaba y se quedaba atascado con bultos.
//!
//! Es shape matching (Müller, Heidelberger, Teschner y Gross, 2005, «Meshless deformations based on
//! shape matching»): sus puntos son los vértices y los centros de sus celdas, pegadas a sus vecinas.
//! En cada subpaso, la forma de reposo se ajusta a donde están (su parte lineal, con el área de
//! reposo), y cada punto va hacia su sitio en ella con un muelle: una gelatina. Sin giro: las celdas
//! van siempre con la punta arriba.
//!
//! Va siempre en su nodo: su centro es el de su forma de reposo alrededor de él, y solo se deforma.
//! Antes se quedaba atrás, atada a su nodo con un muelle, y lo dibujado no era donde estaba el racimo:
//! al saltar su nodo (encajando en otro sitio al arrastrarlo, o apartado por un choque), la gelatina
//! iba en línea recta hacia él y atravesaba a los racimos de en medio (Katana, 2026-12-06: «en ningún
//! caso puede haber superposición»). Los nodos no se superponen nunca (el choque), así que lo
//! dibujado tampoco. Tiembla al moverla como una gelatina sujeta por el medio: cuando su nodo acelera,
//! el medio va con él y el borde se queda atrás ([`Fisica::libre`]), y la forma lo devuelve.
//!
//! Sus puntos no salen de la vista ni entran en las celdas de los demás racimos tal como están (las que
//! se dibujan: deformadas, en su nodo), también los de su pieza: encajados, se tocan cara con cara sin
//! solaparse, así que en reposo no se aprietan, y temblando no se meten uno en otro. Con las de reposo
//! de los demás no bastaba: entre las puntas de dos celdas del borde queda una muesca que no es de
//! ninguna, y dos que temblaban se abombaban a la vez en ella. Contra un muro se aplasta, y al
//! ajustarse con su área, se ensancha hacia los lados.
//!
//! Se simula en la CPU, en microsegundos: unas decenas de puntos por racimo. La burbuja y las celdas
//! se dibujan de lo que deja ([`Deformada`]): de cada celda, su centro y su deformación lineal, la que
//! mejor lleva sus seis vértices de reposo a donde están. La de cada celda y no la del racimo: contra
//! un muro, las celdas que tocan se aplastan más que las de dentro, y con la del racimo, la media,
//! las del borde se dibujaban saliéndose del muro.

use super::camara::vista;
use super::liquido::borde_burbuja;
use super::puente::{Escena, Nodo};
use super::racimo::{ANCHO, CELDA, centros};

/// s: cada subpaso dura esto, vaya la pantalla a la velocidad que vaya.
pub const SUBPASO: f64 = 1.0 / 120.0;

/// Subpasos por fotograma, como mucho: un tirón (la app parada) no la lanza.
pub const MAX_SUBPASOS: u32 = 4;

/// Cómo se mueve la gelatina.
pub struct Fisica {
    /// De 0 a 1, por subpaso: lo que va cada punto hacia su sitio en la forma ajustada. Con 0,08 a
    /// 120 por segundo, un muelle de unos 5 Hz: tiembla sin parecer líquida.
    pub rigidez: f32,
    /// 1/s: lo que frena cada punto.
    pub amortigua: f32,
    /// De 0 a 1: lo que se queda atrás el punto más lejano del centro cuando su nodo acelera (el
    /// medio, nada; entre medias, en proporción a lo lejos que está).
    pub libre: f32,
    /// Mundo/s: el mayor cambio de velocidad de su nodo que la sacude en un fotograma. Un salto
    /// (encajando en otro sitio) no la deshace.
    pub tiron: f32,
    /// De 0 a 1, por subpaso: lo que vuelve su centro al de reposo, en su nodo, cuando un muro lo
    /// aparta. Sin velocidad: no se queda atrás de su nodo ni oscila alrededor.
    pub centra: f32,
    /// De 0 a 1: lo que la forma ajustada sigue a la deformación (con su área de reposo) frente a la
    /// de reposo. Con más, se aplasta y se ensancha más, y vuelve más despacio.
    pub conserva: f32,
}

pub const FISICA: Fisica = Fisica {
    rigidez: 0.08,
    amortigua: 9.0,
    libre: 0.6,
    tiron: 400.0,
    centra: 0.02,
    conserva: 0.5,
};

/// Radios de racimo: un nodo que salta más que esto (al colocarse o al cambiar los racimos) no la
/// sacude: vuelve a su forma, en su sitio.
const SALTO: f32 = 4.0;

/// Las normales de las caras de un hexágono con la punta arriba.
const NORMALES: [[f32; 2]; 6] = [
    [1.0, 0.0],
    [0.5, ANCHO],
    [-0.5, ANCHO],
    [-1.0, 0.0],
    [-0.5, -ANCHO],
    [0.5, -ANCHO],
];

const IDENTIDAD: [[f32; 2]; 2] = [[1.0, 0.0], [0.0, 1.0]];

/// La apotema de una celda pegada a sus vecinas (con la mitad de la separación a cada lado).
pub fn apotema_pegada(factor: f32) -> f32 {
    (CELDA.alto * ANCHO + CELDA.separacion) * 0.5 * factor
}

fn suma(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn resta(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn escalar(a: [f32; 2], s: f32) -> [f32; 2] {
    [a[0] * s, a[1] * s]
}

fn media(puntos: &[[f32; 2]]) -> [f32; 2] {
    let n = puntos.len().max(1) as f32;
    puntos
        .iter()
        .fold([0.0, 0.0], |m, p| [m[0] + p[0] / n, m[1] + p[1] / n])
}

fn por(m: &[[f32; 2]; 2], q: [f32; 2]) -> [f32; 2] {
    [m[0][0] * q[0] + m[0][1] * q[1], m[1][0] * q[0] + m[1][1] * q[1]]
}

fn producto(a: &[[f32; 2]; 2], b: &[[f32; 2]; 2]) -> [[f32; 2]; 2] {
    [
        [
            a[0][0] * b[0][0] + a[0][1] * b[1][0],
            a[0][0] * b[0][1] + a[0][1] * b[1][1],
        ],
        [
            a[1][0] * b[0][0] + a[1][1] * b[1][0],
            a[1][0] * b[0][1] + a[1][1] * b[1][1],
        ],
    ]
}

fn determinante(m: &[[f32; 2]; 2]) -> f32 {
    m[0][0] * m[1][1] - m[0][1] * m[1][0]
}

fn inversa(m: &[[f32; 2]; 2]) -> Option<[[f32; 2]; 2]> {
    let d = determinante(m);
    (d.abs() > 1e-9).then(|| [[m[1][1] / d, -m[0][1] / d], [-m[1][0] / d, m[0][0] / d]])
}

/// Lo que más se estira o se encoge una celda dibujada por cada eje: aplastada contra un muro, no
/// se dibuja como una raya ni se da la vuelta.
const ESTIRA: [f32; 2] = [0.25, 3.0];

/// `a` con lo que estira por cada eje (sus valores singulares) entre los de [`ESTIRA`]: la
/// descomposición de una 2 × 2, A = giro(φ) · diag(sx, sy) · giro(θ), en forma cerrada. Una que se da
/// la vuelta (sy < 0) queda sin darse la vuelta, encogida lo más.
fn acotar(a: [[f32; 2]; 2]) -> [[f32; 2]; 2] {
    let (e, f) = ((a[0][0] + a[1][1]) * 0.5, (a[0][0] - a[1][1]) * 0.5);
    let (g, h) = ((a[1][0] + a[0][1]) * 0.5, (a[1][0] - a[0][1]) * 0.5);
    let (q, r) = (e.hypot(h), f.hypot(g));
    let (sx, sy) = (q + r, q - r);
    let (a1, a2) = (g.atan2(f), h.atan2(e));
    let (theta, phi) = ((a2 - a1) * 0.5, (a2 + a1) * 0.5);
    let (sx, sy) = (sx.clamp(ESTIRA[0], ESTIRA[1]), sy.clamp(ESTIRA[0], ESTIRA[1]));
    let giro = |t: f32| [[t.cos(), -t.sin()], [t.sin(), t.cos()]];
    producto(&producto(&giro(phi), &[[sx, 0.0], [0.0, sy]]), &giro(theta))
}

/// Σ p qᵀ de dos listas de vectores.
fn suma_exterior<'a>(pares: impl Iterator<Item = ([f32; 2], &'a [f32; 2])>) -> [[f32; 2]; 2] {
    let mut s = [[0.0_f32; 2]; 2];
    for (p, q) in pares {
        s[0][0] += p[0] * q[0];
        s[0][1] += p[0] * q[1];
        s[1][0] += p[1] * q[0];
        s[1][1] += p[1] * q[1];
    }
    s
}

/// Lo que se dibuja de una gelatina: de cada celda, su centro (mundo) y su deformación lineal, por
/// filas.
#[derive(Clone, Debug, PartialEq)]
pub struct Deformada {
    pub centros: Vec<[f32; 2]>,
    pub lineales: Vec<[[f32; 2]; 2]>,
}

/// La gelatina de un racimo.
#[derive(Clone, Debug)]
pub struct Gelatina {
    celdas: u32,
    /// Los puntos en reposo, respecto de su centro (el medio de todos), y ese centro respecto del
    /// nodo.
    reposo: Vec<[f32; 2]>,
    centro_reposo: [f32; 2],
    /// La inversa de Σ q qᵀ de los puntos en reposo: la del ajuste lineal.
    aqq_inv: [[f32; 2]; 2],
    /// Dónde están y a qué velocidad, respecto de su nodo.
    x: Vec<[f32; 2]>,
    v: Vec<[f32; 2]>,
    /// Lo que se queda atrás cada punto cuando su nodo acelera: `libre` por lo lejos que está del
    /// centro, en partes del más lejano.
    suelto: Vec<f32>,
    /// Su nodo en el último fotograma simulado (mundo), y su velocidad entonces.
    nodo: [f32; 2],
    velocidad: [f32; 2],
    /// De cada celda, en su orden: el índice, entre los puntos, de su centro y de sus seis vértices.
    de_celda: Vec<(usize, [usize; 6])>,
    /// Los seis vértices de una celda en reposo, respecto de su centro, y la inversa de su Σ q qᵀ.
    vertices: [[f32; 2]; 6],
    celda_inv: [[f32; 2]; 2],
}

impl Gelatina {
    /// La de un racimo de `celdas` celdas, en reposo en `nodo` (mundo), con el factor de la cámara.
    pub fn nueva(celdas: u32, nodo: [f32; 2], factor: f32) -> Self {
        let cs: Vec<[f32; 2]> = centros(celdas, CELDA.alto, CELDA.separacion)
            .into_iter()
            .map(|c| escalar(c, factor))
            .collect();
        // los puntos: los centros de las celdas y sus vértices, sin repetir los que comparten
        let punta = apotema_pegada(factor) / ANCHO;
        let vertices: [[f32; 2]; 6] = std::array::from_fn(|k| {
            let a = (30.0 + 60.0 * k as f32).to_radians();
            [punta * a.cos(), punta * a.sin()]
        });
        let mut puntos: Vec<[f32; 2]> = cs.clone();
        let mut de_celda: Vec<(usize, [usize; 6])> = Vec::with_capacity(cs.len());
        for (i, c) in cs.iter().enumerate() {
            let mut suyos = [0; 6];
            for (k, v) in vertices.iter().enumerate() {
                let p = suma(*c, *v);
                suyos[k] = match puntos
                    .iter()
                    .position(|q| (q[0] - p[0]).hypot(q[1] - p[1]) < punta * 0.1)
                {
                    Some(j) => j,
                    None => {
                        puntos.push(p);
                        puntos.len() - 1
                    }
                };
            }
            de_celda.push((i, suyos));
        }
        let centro = media(&puntos);
        let reposo: Vec<[f32; 2]> = puntos.iter().map(|p| resta(*p, centro)).collect();
        let lejos = reposo.iter().map(|q| q[0].hypot(q[1])).fold(0.0, f32::max).max(1e-6);
        let suelto = reposo.iter().map(|q| FISICA.libre * q[0].hypot(q[1]) / lejos).collect();
        let aqq = suma_exterior(reposo.iter().map(|q| (*q, q)));
        let vqq = suma_exterior(vertices.iter().map(|q| (*q, q)));
        let mut g = Gelatina {
            celdas,
            reposo,
            centro_reposo: centro,
            aqq_inv: inversa(&aqq).unwrap_or(IDENTIDAD),
            x: Vec::new(),
            v: Vec::new(),
            suelto,
            nodo,
            velocidad: [0.0, 0.0],
            de_celda,
            vertices,
            celda_inv: inversa(&vqq).unwrap_or(IDENTIDAD),
        };
        g.colocar(nodo);
        g
    }

    /// En reposo, en `nodo`.
    fn colocar(&mut self, nodo: [f32; 2]) {
        self.x = self.reposo.iter().map(|q| suma(self.centro_reposo, *q)).collect();
        self.v = vec![[0.0, 0.0]; self.x.len()];
        self.nodo = nodo;
        self.velocidad = [0.0, 0.0];
    }

    /// Su nodo pasó a `nodo` en `dt` segundos: la sacude lo que cambió su velocidad (el borde se
    /// queda atrás) y la simula `subpasos` subpasos de `h` segundos, con su nodo de camino en línea
    /// recta.
    fn avanzar(&mut self, nodo: [f32; 2], dt: f32, subpasos: u32, h: f32, muros: &Muros) {
        if dt <= 0.0 {
            return;
        }
        let velocidad = escalar(resta(nodo, self.nodo), 1.0 / dt);
        let mut cambio = resta(velocidad, self.velocidad);
        let largo = cambio[0].hypot(cambio[1]);
        if largo > FISICA.tiron {
            cambio = escalar(cambio, FISICA.tiron / largo);
        }
        // sin su media: la sacudida la deforma, no la desplaza (lo que va con su nodo, va en él)
        let medio = self.suelto.iter().sum::<f32>() / self.suelto.len().max(1) as f32;
        for (v, s) in self.v.iter_mut().zip(&self.suelto) {
            *v = resta(*v, escalar(cambio, *s - medio));
        }
        let desde = self.nodo;
        for k in 1..=subpasos {
            let en = suma(desde, escalar(resta(nodo, desde), k as f32 / subpasos as f32));
            self.paso(en, h, muros);
        }
        self.nodo = nodo;
        self.velocidad = velocidad;
    }

    /// Un subpaso de `h` segundos con su nodo en `nodo`: hacia su forma, con su centro en el de
    /// reposo, y fuera de los muros.
    fn paso(&mut self, nodo: [f32; 2], h: f32, muros: &Muros) {
        let f = &FISICA;
        let c = media(&self.x);
        // la forma ajustada: la deformación lineal que mejor lleva la de reposo a donde están, con el
        // área de reposo, mezclada con la de reposo
        let apq = suma_exterior(self.x.iter().map(|x| resta(*x, c)).zip(self.reposo.iter()));
        let a = producto(&apq, &self.aqq_inv);
        let det = determinante(&a);
        let con_area = if det > 1e-6 {
            let s = det.sqrt();
            [[a[0][0] / s, a[0][1] / s], [a[1][0] / s, a[1][1] / s]]
        } else {
            IDENTIDAD
        };
        let b = f.conserva;
        let m = [
            [b * con_area[0][0] + (1.0 - b), b * con_area[0][1]],
            [b * con_area[1][0], b * con_area[1][1] + (1.0 - b)],
        ];
        let frena = (-f.amortigua * h).exp();
        let antes = self.x.clone();
        for ((x, v), q) in self.x.iter_mut().zip(self.v.iter_mut()).zip(&self.reposo) {
            let meta = suma(c, por(&m, *q));
            *v = escalar(suma(*v, escalar(resta(meta, *x), f.rigidez / h)), frena);
            *x = suma(*x, escalar(*v, h));
        }
        // su centro, hacia el de reposo: va en su nodo, y solo se deforma; lo que un muro lo aparte,
        // vuelve sin velocidad
        let corrige = escalar(resta(self.centro_reposo, media(&self.x)), f.centra);
        for x in &mut self.x {
            *x = suma(*x, corrige);
        }
        // fuera de los muros (en mundo): lo que choca se queda en el muro, sin la velocidad hacia él
        for (x, (v, a)) in self.x.iter_mut().zip(self.v.iter_mut().zip(&antes)) {
            *x = resta(muros.fuera(suma(nodo, *x)), nodo);
            *v = escalar(resta(*x, *a), 1.0 / h);
        }
        // sin la velocidad del conjunto: la lleva su nodo
        let comun = media(&self.v);
        for v in &mut self.v {
            *v = resta(*v, comun);
        }
    }

    /// Lo que se dibuja de ella: de cada celda, el centro de sus seis vértices y la deformación lineal
    /// que mejor los lleva de su reposo a donde están, acotada ([`acotar`]).
    pub fn deformada(&self) -> Deformada {
        let mut d = self.local();
        for c in &mut d.centros {
            *c = suma(self.nodo, *c);
        }
        d
    }

    /// Lo que se dibuja de ella, con los centros respecto de su nodo.
    fn local(&self) -> Deformada {
        let mut centros = Vec::with_capacity(self.de_celda.len());
        let mut lineales = Vec::with_capacity(self.de_celda.len());
        for (_, suyos) in &self.de_celda {
            // su centro, el de sus seis vértices: el de su punto central, contra un muro, no lo es, y
            // el ajuste alrededor de él dibujaba la celda más allá de sus vértices
            let centro = suyos
                .iter()
                .fold([0.0, 0.0], |m, &k| suma(m, escalar(self.x[k], 1.0 / 6.0)));
            let apq = suma_exterior(
                suyos
                    .iter()
                    .map(|&k| resta(self.x[k], centro))
                    .zip(self.vertices.iter()),
            );
            let a = producto(&apq, &self.celda_inv);
            centros.push(centro);
            lineales.push(acotar(a));
        }
        Deformada { centros, lineales }
    }
}

/// Una celda ajena, como se dibuja: su centro (mundo), su deformación lineal y la inversa.
#[derive(Clone, Copy)]
struct Ajena {
    centro: [f32; 2],
    lineal: [[f32; 2]; 2],
    inversa: [[f32; 2]; 2],
}

/// Lo que no deja pasar a los puntos de una gelatina: la vista, encogida en lo que asoma su burbuja
/// más allá de sus celdas, y las celdas de los demás racimos como se dibujan (pegadas a sus vecinas).
struct Muros {
    vista: Option<[f32; 4]>,
    celdas: Vec<Ajena>,
    apotema: f32,
}

impl Muros {
    fn fuera(&self, mut x: [f32; 2]) -> [f32; 2] {
        // las celdas ajenas: por la cara más cercana, en la celda sin deformar (donde es un hexágono)
        // y de vuelta; dos vueltas, por si una la deja en la vecina
        for _ in 0..2 {
            for c in &self.celdas {
                let u = por(&c.inversa, resta(x, c.centro));
                let (cara, m) = NORMALES
                    .iter()
                    .map(|n| (n, n[0] * u[0] + n[1] * u[1]))
                    .fold((&NORMALES[0], f32::MIN), |a, b| if b.1 > a.1 { b } else { a });
                if m < self.apotema {
                    x = suma(c.centro, por(&c.lineal, suma(u, escalar(*cara, self.apotema - m))));
                }
            }
        }
        if let Some(v) = self.vista {
            x = [x[0].clamp(v[0], v[2].max(v[0])), x[1].clamp(v[1], v[3].max(v[1]))];
        }
        x
    }
}

/// Las gelatinas de la escena, una por racimo, de un fotograma al siguiente.
#[derive(Debug, Default)]
pub struct Gelatinas {
    gelatinas: Vec<Option<Gelatina>>,
    anterior: Option<f64>,
    acumulado: f64,
}

impl Gelatinas {
    /// Las simula hasta `ahora` (s) con los racimos de la escena y deja lo que se dibuja de cada uno:
    /// `None`, los nodos sin celdas.
    pub fn avanzar(&mut self, escena: &Escena, nodos: &[Nodo], ahora: f64) -> Vec<Option<Deformada>> {
        let n = (escena.cuenta_nodos as usize).min(nodos.len());
        let nodos = &nodos[..n];
        let factor = if escena.factor_radio > 0.0 {
            escena.factor_radio
        } else {
            1.0
        };
        let dt = self
            .anterior
            .map_or(0.0, |a| (ahora - a).clamp(0.0, SUBPASO * f64::from(MAX_SUBPASOS)));
        self.anterior = Some(ahora);
        self.acumulado += dt;
        let subpasos = ((self.acumulado / SUBPASO + 1e-6).floor() as u32).min(MAX_SUBPASOS);
        self.acumulado = (self.acumulado - f64::from(subpasos) * SUBPASO).clamp(0.0, SUBPASO);
        self.gelatinas.resize(n, None);
        let apotema = apotema_pegada(factor);
        let bien = |p: &Nodo| p.celdas > 0 && p.x.is_finite() && p.y.is_finite();
        // cada una, la de su racimo (nueva si cambió), y sin sacudir si su nodo saltó lejos
        for (i, p) in nodos.iter().enumerate() {
            let nodo = [p.x, p.y];
            let g = &mut self.gelatinas[i];
            if !bien(p) {
                *g = None;
            } else if g.as_ref().is_none_or(|g| g.celdas != p.celdas) {
                *g = Some(Gelatina::nueva(p.celdas, nodo, factor));
            } else if let Some(g) = g.as_mut()
                && (g.nodo[0] - nodo[0]).hypot(g.nodo[1] - nodo[1]) > SALTO * p.radio.max(1.0) * factor
            {
                g.colocar(nodo);
            }
        }
        // las celdas de cada una como están, en su nodo de ahora: los muros de las demás
        let celdas_de: Vec<Vec<Ajena>> = nodos
            .iter()
            .zip(&self.gelatinas)
            .map(|(p, g)| {
                let Some(g) = g else { return Vec::new() };
                let d = g.local();
                d.centros
                    .iter()
                    .zip(&d.lineales)
                    .map(|(c, l)| Ajena {
                        centro: [p.x + c[0], p.y + c[1]],
                        lineal: *l,
                        inversa: inversa(l).unwrap_or(IDENTIDAD),
                    })
                    .collect()
            })
            .collect();
        let v = vista(escena);
        let mut salida = Vec::with_capacity(n);
        for (i, p) in nodos.iter().enumerate() {
            let Some(g) = self.gelatinas[i].as_mut() else {
                salida.push(None);
                continue;
            };
            let nodo = [p.x, p.y];
            let borde = borde_burbuja(p.radio, factor);
            let alcance = p.radio * factor * 4.0 + apotema * 4.0;
            let muros = Muros {
                vista: v.map(|v| [v[0] + borde, v[1] + borde, v[2] - borde, v[3] - borde]),
                celdas: (0..n)
                    .filter(|&k| k != i)
                    .flat_map(|k| celdas_de[k].iter().copied())
                    .filter(|c| (c.centro[0] - p.x).hypot(c.centro[1] - p.y) < alcance)
                    .collect(),
                apotema,
            };
            g.avanzar(nodo, dt as f32, subpasos, SUBPASO as f32, &muros);
            // sin subpasos, igual en su nodo
            g.nodo = nodo;
            salida.push(Some(g.deformada()));
        }
        salida
    }
}

#[cfg(test)]
mod tests {
    use super::{Deformada, Gelatinas, NORMALES, SUBPASO, apotema_pegada};
    use crate::colmena::camara::vista;
    use crate::colmena::liquido::{HOLGURA_BURBUJA, borde_burbuja};
    use crate::colmena::puente::{Escena, Nodo};
    use crate::colmena::racimo::{CELDA, centros, radio_racimo};

    fn racimo(x: f32, y: f32, celdas: u32) -> Nodo {
        Nodo {
            x,
            y,
            radio: radio_racimo(celdas),
            rgba: 0xffff_ffff,
            celdas,
        }
    }

    fn escena(cuantos: u32) -> Escena {
        Escena {
            escala: 1.0,
            factor_radio: 1.0,
            cuenta_nodos: cuantos,
            ancho: 800,
            alto: 600,
            ..Escena::default()
        }
    }

    /// Simula `segundos` con los nodos quietos y devuelve lo último.
    fn simular(g: &mut Gelatinas, e: &Escena, nodos: &[Nodo], desde: f64, segundos: f64) -> Vec<Option<Deformada>> {
        let mut t = desde;
        let mut ultimo = Vec::new();
        while t <= desde + segundos {
            ultimo = g.avanzar(e, nodos, t);
            t += 1.0 / 60.0;
        }
        ultimo
    }

    fn cerca(a: f32, b: f32, h: f32) -> bool {
        (a - b).abs() < h
    }

    fn sin_deformar(d: &Deformada, h: f32) -> bool {
        d.lineales.iter().all(|l| {
            cerca(l[0][0], 1.0, h) && cerca(l[1][1], 1.0, h) && cerca(l[0][1], 0.0, h) && cerca(l[1][0], 0.0, h)
        })
    }

    /// Las celdas de su racimo en reposo, alrededor de su nodo.
    fn en_reposo(d: &Deformada, n: &Nodo, h: f32) -> bool {
        d.centros
            .iter()
            .zip(centros(n.celdas, CELDA.alto, CELDA.separacion))
            .all(|(c, r)| cerca(c[0], n.x + r[0], h) && cerca(c[1], n.y + r[1], h))
    }

    fn medio(d: &Deformada) -> [f32; 2] {
        let n = d.centros.len() as f32;
        d.centros
            .iter()
            .fold([0.0, 0.0], |m, c| [m[0] + c[0] / n, m[1] + c[1] / n])
    }

    /// Lo que más se mete una celda dibujada de `a` en una de `b` (sus centros más cerca que lo que
    /// miden dos celdas de lado a lado); 0 o menos, nada.
    fn se_mete(a: &Deformada, b: &Deformada) -> f32 {
        let ancho = CELDA.alto * super::ANCHO;
        let mut m = f32::MIN;
        for p in &a.centros {
            for q in &b.centros {
                let u = [p[0] - q[0], p[1] - q[1]];
                let lejos = NORMALES
                    .iter()
                    .map(|n| n[0] * u[0] + n[1] * u[1])
                    .fold(f32::MIN, f32::max);
                m = m.max(ancho - lejos);
            }
        }
        m
    }

    /// Acotar deja igual lo que está dentro de lo que se estira, y lleva a su tope lo que no, por cada
    /// eje: una celda aplastada a una raya queda en un cuarto; una dada la vuelta, sin darse la vuelta.
    #[test]
    fn acotar_por_cada_eje() {
        let igual = |a: [[f32; 2]; 2], b: [[f32; 2]; 2]| (0..2).all(|i| (0..2).all(|j| cerca(a[i][j], b[i][j], 1e-5)));
        for a in [
            [[0.9, 0.1], [-0.2, 1.3]],
            [[1.0, 0.0], [0.0, 1.0]],
            [[0.5, 0.0], [0.0, 2.0]],
        ] {
            assert!(igual(super::acotar(a), a), "{a:?} {:?}", super::acotar(a));
        }
        assert!(igual(
            super::acotar([[0.05, 0.0], [0.0, 1.1]]),
            [[0.25, 0.0], [0.0, 1.1]]
        ));
        assert!(igual(
            super::acotar([[-0.5, 0.0], [0.0, 1.0]]),
            [[0.25, 0.0], [0.0, 1.0]]
        ));
        assert!(igual(super::acotar([[5.0, 0.0], [0.0, 1.0]]), [[3.0, 0.0], [0.0, 1.0]]));
    }

    /// Quieta, en su sitio, su forma exacta: las celdas donde las pone su racimo, sin deformar.
    #[test]
    fn en_reposo_es_su_forma_exacta() {
        let mut g = Gelatinas::default();
        let n = racimo(10.0, 20.0, 7);
        let d = simular(&mut g, &escena(1), &[n], 0.0, 2.0);
        let d = d[0].as_ref().expect("con celdas");
        assert!(sin_deformar(d, 1e-4), "{:?}", d.lineales);
        assert!(en_reposo(d, &n, 1e-3));
    }

    /// Va siempre en su nodo: movida de golpe, su centro está ya allí, se deforma (el borde se queda
    /// atrás) y al cabo de un rato vuelve a su forma.
    #[test]
    fn va_en_su_nodo_tiembla_y_vuelve() {
        let mut g = Gelatinas::default();
        let e = escena(1);
        for k in 0..30 {
            g.avanzar(&e, &[racimo(0.0, 0.0, 7)], f64::from(k) / 60.0);
        }
        let n = racimo(30.0, 0.0, 7);
        let pronto = g.avanzar(&e, &[n], 30.0 / 60.0);
        let d = pronto[0].as_ref().expect("con celdas");
        let reposo = centros(7, CELDA.alto, CELDA.separacion);
        let m = reposo.iter().fold(0.0, |s, c| s + c[0]) / reposo.len() as f32;
        // en su nodo: el medio de sus celdas, a menos de una unidad (deformada, las del medio van algo
        // por delante de las del borde; antes, atada con un muelle, se quedaba 30 atrás)
        assert!(cerca(medio(d)[0], 30.0 + m, 1.0), "en su nodo: {:?}", medio(d));
        assert!(
            !en_reposo(d, &n, 0.5),
            "tiembla: sus celdas se mueven unas respecto de otras"
        );
        let tarde = simular(&mut g, &e, &[n], 31.0 / 60.0, 2.5);
        let d = tarde[0].as_ref().expect("con celdas");
        assert!(sin_deformar(d, 2e-3) && en_reposo(d, &n, 0.05), "{:?}", d.lineales);
    }

    /// Contra el borde de la vista se aplasta: llevada lo más lejos que deja el arrastre (su nodo, a
    /// 0,7 radios del borde), la celda que más llega se estrecha hacia él y se ensancha a lo largo, y
    /// ninguna sale de la vista con su burbuja. Lejos del borde, vuelve a su forma.
    #[test]
    fn contra_el_borde_se_aplasta_y_vuelve() {
        let mut g = Gelatinas::default();
        let e = escena(1);
        let v = vista(&e).expect("con vista");
        let d = simular(&mut g, &e, &[racimo(v[2] - 0.7 * radio_racimo(7), 0.0, 7)], 0.0, 1.5);
        let d = d[0].as_ref().expect("con celdas");
        let borde = borde_burbuja(radio_racimo(7), 1.0);
        let apotema = apotema_pegada(1.0);
        let k = (0..d.centros.len())
            .max_by(|&i, &j| d.centros[i][0].total_cmp(&d.centros[j][0]))
            .unwrap_or(0);
        let l = d.lineales[k];
        assert!(l[0][0] < 0.95 && l[1][1] > 1.0, "aplastada: {l:?}");
        // sus vértices no pasan del muro (la vista encogida en su borde); la celda, ajustada a ellos
        // con una deformación lineal, lo pasa como mucho en la holgura de la burbuja, así que su
        // burbuja no sale de la vista
        for (c, l) in d.centros.iter().zip(&d.lineales) {
            let lado = c[0] + apotema * l[0][0];
            assert!(lado <= v[2] - borde + HOLGURA_BURBUJA, "{c:?} {l:?}");
            assert!(lado + borde - HOLGURA_BURBUJA <= v[2], "la burbuja, dentro");
        }
        let n = racimo(0.0, 0.0, 7);
        let d = simular(&mut g, &e, &[n], 1.6, 3.0);
        let d = d[0].as_ref().expect("con celdas");
        assert!(sin_deformar(d, 2e-3) && en_reposo(d, &n, 0.05));
    }

    /// Empujada por otro racimo (su nodo, apartado por el choque, pegado al del que empuja, que
    /// arranca de golpe), sus celdas no entran en las del otro, ni las del otro en las suyas, en
    /// ningún fotograma; parados, vuelven a su forma.
    #[test]
    fn empujada_no_se_mete_en_la_otra() {
        let a = apotema_pegada(1.0);
        let e = escena(2);
        let mut g = Gelatinas::default();
        let en = |x: f32| [racimo(x, 0.0, 7), racimo(x + 6.0 * a, 0.0, 7)];
        let mut t = 0.0;
        simular(&mut g, &e, &en(-200.0), t, 0.5);
        t += 0.5;
        // los dos, a 300 por segundo, como al arrastrar A contra B
        for k in 0..90 {
            let d = g.avanzar(&e, &en(-200.0 + 5.0 * k as f32), t);
            t += 1.0 / 60.0;
            let (Some(x), Some(y)) = (&d[0], &d[1]) else {
                panic!("con celdas")
            };
            assert!(se_mete(x, y) <= 0.0, "fotograma {k}: {}", se_mete(x, y));
        }
        let d = simular(&mut g, &e, &en(-200.0 + 5.0 * 89.0), t, 3.0);
        for r in &d {
            let r = r.as_ref().expect("con celdas");
            assert!(sin_deformar(r, 2e-3), "{:?}", r.lineales);
        }
    }

    /// Dos racimos encajados cara con cara (como en una pieza) no se aprietan: en reposo, su forma.
    #[test]
    fn encajados_no_se_aprietan() {
        let a = apotema_pegada(1.0);
        let nodos = [racimo(0.0, 0.0, 7), racimo(6.0 * a, 0.0, 7)];
        let d = simular(&mut Gelatinas::default(), &escena(2), &nodos, 0.0, 1.0);
        for (r, n) in d.iter().zip(&nodos) {
            let r = r.as_ref().expect("con celdas");
            assert!(sin_deformar(r, 1e-4) && en_reposo(r, n, 1e-3));
        }
    }

    /// Sin celdas, nada que dibujar; y un salto grande no la sacude.
    #[test]
    fn sin_celdas_nada_y_un_salto_no_la_sacude() {
        let mut g = Gelatinas::default();
        let e = escena(1);
        assert!(g.avanzar(&e, &[racimo(0.0, 0.0, 0)], 0.0)[0].is_none());
        simular(&mut g, &e, &[racimo(0.0, 0.0, 5)], 0.0, 0.2);
        let n = racimo(250.0, 0.0, 5);
        let d = g.avanzar(&e, &[n], 0.2 + SUBPASO);
        let d = d[0].as_ref().expect("con celdas");
        assert!(sin_deformar(d, 1e-4) && en_reposo(d, &n, 1e-3));
    }
}
