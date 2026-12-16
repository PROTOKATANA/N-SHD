//! Golden bit a bit de la colmena: escenarios fijos, fotograma a fotograma como el visor
//! (`EscenaColmena::avanzar` en visor/visor.cc): `unir`, `piezas`, `separar`, `piezas_vistas`,
//! y después `rellenar_liquido` (en la cámara) y `EstadoRacimos::rellenar`, con vista y `dt` 1/60
//! (el primer fotograma, 0, como en el visor). Cada fotograma se pliega en un FNV-1a de 64 bits
//! sobre `to_bits()` de cada f32 y los enteros. Las constantes de los diez primeros escenarios
//! salen de la base f241346, las de los siguientes de la base 6ea4cc1 y las de los dos últimos
//! (el arranque de 128 y el reposo con sus interrupciones) de la base 1e051e9; las bases dan los
//! mismos bits: si un cambio mueve un solo bit, la constante deja de coincidir y la prueba falla.

use super::camara::camara_de;
use super::choque::{ChoqueRacimos, choque_racimos};
use super::liquido::rellenar_liquido_en_camara;
use super::puente::{CamaraGpu, Escena, LiquidoGpu, Nodo, RacimosGpu};
use super::racimo::{EstadoRacimos, estado_racimos, radio_racimo};
use super::union::{UnionRacimos, union_racimos};

const FNV_INICIO: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIMO: u64 = 0x0000_0100_0000_01b3;

fn pliega(h: u64, v: u64) -> u64 {
    let mut h = h;
    for b in v.to_le_bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(FNV_PRIMO);
    }
    h
}

fn pliega_f32(h: u64, v: f32) -> u64 {
    pliega(h, u64::from(v.to_bits()))
}

fn pliega_u32(h: u64, v: u32) -> u64 {
    pliega(h, u64::from(v))
}

/// Una escena fija corriendo como el visor, con su hash acumulado.
struct Sim {
    escena: Escena,
    nodos: Vec<Nodo>,
    aristas: Vec<u32>,
    union: Box<UnionRacimos>,
    choque: Box<ChoqueRacimos>,
    estado: Box<EstadoRacimos>,
    hash: u64,
    fotograma: u32,
    /// `dt` forzado para los fotogramas que lo pidan; None, el de siempre (0 y luego 1/60).
    dt_forzado: Option<f32>,
}

impl Sim {
    fn nueva(nodos: Vec<Nodo>, ancho: u32, alto: u32) -> Sim {
        let n = nodos.len();
        let mut aristas = Vec::new();
        for i in 0..n.saturating_sub(1) {
            aristas.push(i as u32);
            aristas.push(i as u32 + 1);
        }
        Sim {
            escena: Escena {
                centro_x: 0.0,
                centro_y: 0.0,
                escala: 1.5,
                factor_radio: 1.0,
                cuenta_nodos: n as u32,
                ancho,
                alto,
                ..Escena::default()
            },
            nodos,
            aristas,
            union: union_racimos(),
            choque: choque_racimos(),
            estado: estado_racimos(),
            hash: FNV_INICIO,
            fotograma: 0,
            dt_forzado: None,
        }
    }

    fn fijar_factor(&mut self, factor: f32) {
        self.escena.factor_radio = factor;
    }

    fn limitar_cache(&mut self, bytes: usize) {
        self.union.limitar_cache_ranuras(bytes);
    }

    /// Un fotograma. `destino`, adónde lleva el ratón al arrastrado (mundo), clavado como en
    /// `agarrar` del visor (el centro, dentro de la ventana); `mayus`, con su pieza.
    fn paso(&mut self, arrastrado: Option<usize>, destino: Option<[f32; 2]>, mayus: bool) {
        if let (Some(k), Some(d)) = (arrastrado, destino) {
            let dentro_x = (self.escena.ancho as f32 * 0.5 / self.escena.escala - self.nodos[k].radio * 0.7).max(0.0);
            let dentro_y = (self.escena.alto as f32 * 0.5 / self.escena.escala - self.nodos[k].radio * 0.7).max(0.0);
            self.nodos[k].x = d[0].clamp(-dentro_x, dentro_x);
            self.nodos[k].y = d[1].clamp(-dentro_y, dentro_y);
        }
        let dt = self
            .dt_forzado
            .unwrap_or(if self.fotograma == 0 { 0.0 } else { 1.0 / 60.0 });
        let codigo = arrastrado.map_or(0, |k| k as u32 + 1);
        let movio = self.union.unir(&self.escena, &mut self.nodos, codigo, mayus, dt);
        let piezas = self.union.piezas(self.nodos.len() as u32);
        let junto = self.choque.separar(&self.escena, &mut self.nodos, codigo, &piezas, dt);
        let vistas = self.union.piezas_vistas(&self.escena, &self.nodos);
        let mut camara: CamaraGpu = camara_de(&self.escena, self.escena.ancho, self.escena.alto);
        let mut liquido = LiquidoGpu::vacio();
        let hay_liquido = rellenar_liquido_en_camara(
            &self.escena,
            &self.nodos,
            &self.aristas,
            &vistas,
            &mut liquido,
            &mut camara,
            true,
        );
        let mut racimos = RacimosGpu::vacio();
        let hay_racimos = self.estado.rellenar(&self.escena, &self.nodos, &mut racimos);
        let mut h = self.hash;
        h = pliega(h, u64::from(movio));
        h = pliega(h, u64::from(junto));
        h = pliega(h, u64::from(hay_liquido));
        h = pliega(h, u64::from(hay_racimos));
        for n in &self.nodos {
            h = pliega_f32(h, n.x);
            h = pliega_f32(h, n.y);
            h = pliega_f32(h, n.radio);
            h = pliega_u32(h, n.rgba);
            h = pliega_u32(h, n.celdas);
        }
        for p in &piezas {
            h = pliega_u32(h, *p);
        }
        for p in &vistas {
            h = pliega_u32(h, *p);
        }
        for v in camara.transform.iter().chain(&camara.caja).chain(&camara.extra) {
            h = pliega_f32(h, *v);
        }
        for v in liquido
            .forma
            .iter()
            .chain(&liquido.cuenta)
            .chain(&liquido.rejilla)
            .chain(&liquido.anillo)
        {
            h = pliega_f32(h, *v);
        }
        for n in &liquido.nodos {
            for v in n {
                h = pliega_f32(h, *v);
            }
        }
        for n in &liquido.colores {
            for v in n {
                h = pliega_f32(h, *v);
            }
        }
        for a in &liquido.aristas {
            for v in a {
                h = pliega_u32(h, *v);
            }
        }
        for c in &liquido.celdas {
            for v in c {
                h = pliega_u32(h, *v);
            }
        }
        for c in &liquido.indices {
            for v in c {
                h = pliega_u32(h, *v);
            }
        }
        for v in racimos.forma.iter().chain(&racimos.cuenta) {
            h = pliega_f32(h, *v);
        }
        for c in &racimos.colores {
            for v in c {
                h = pliega_f32(h, *v);
            }
        }
        for r in &racimos.racimos {
            for v in r {
                h = pliega_u32(h, *v);
            }
        }
        for c in &racimos.celdas {
            for v in c {
                h = pliega_f32(h, *v);
            }
        }
        self.hash = h;
        self.fotograma += 1;
    }
}

const COLORES: [u32; 6] = [
    0x89b4_faff,
    0xf38b_a8ff,
    0xa6e3_a1ff,
    0xf9e2_afff,
    0xcba6_f7ff,
    0xfab3_87ff,
];

fn nodo(x: f32, y: f32, celdas: u32, i: usize) -> Nodo {
    Nodo {
        x,
        y,
        radio: radio_racimo(celdas),
        rgba: COLORES[i % 6],
        celdas,
    }
}

/// Como `colocar` del visor sin guion: una elipse que cabe en la ventana.
fn colocados(celdas: &[u32], ancho: u32, alto: u32) -> Vec<Nodo> {
    let escala = 1.5f32;
    let radio = celdas.iter().map(|&c| radio_racimo(c)).fold(0.0f32, f32::max) * 1.25;
    let borde_x = ancho as f32 * 0.5 / escala;
    let borde_y = alto as f32 * 0.5 / escala;
    let rx = (borde_x - radio * 1.6).max(radio) * 0.8;
    let ry = (borde_y - radio * 1.6).max(radio) * 0.8;
    let n = celdas.len() as f32;
    celdas
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let a = std::f32::consts::TAU * i as f32 / n;
            nodo(rx * a.cos(), ry * a.sin(), c, i)
        })
        .collect()
}

fn tramo(desde: [f32; 2], hasta: [f32; 2], t: f32) -> [f32; 2] {
    [
        desde[0] + (hasta[0] - desde[0]) * t,
        desde[1] + (hasta[1] - desde[1]) * t,
    ]
}

/// El arrastrado cruza la escena por encima de los demás y se suelta (6 racimos).
#[test]
fn golden_atraviesa_otros_racimos() {
    let mut sim = Sim::nueva(colocados(&[5, 3, 10, 7, 2, 4], 900, 600), 900, 600);
    let desde = [sim.nodos[0].x, sim.nodos[0].y];
    let hasta = [sim.nodos[3].x, sim.nodos[3].y];
    for f in 0..120 {
        sim.paso(Some(0), Some(tramo(desde, hasta, f as f32 / 119.0)), false);
    }
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 12807168341505566522, "golden atraviesa");
}

/// Uno llevado contra una esquina de la vista, tenido ahí y soltado (6 racimos).
#[test]
fn golden_contra_una_esquina() {
    let mut sim = Sim::nueva(colocados(&[5, 3, 10, 7, 2, 4], 900, 600), 900, 600);
    let desde = [sim.nodos[1].x, sim.nodos[1].y];
    let esquina = [290.0, 190.0];
    for f in 0..60 {
        sim.paso(Some(1), Some(tramo(desde, esquina, f as f32 / 59.0)), false);
    }
    for _ in 0..30 {
        sim.paso(Some(1), Some(esquina), false);
    }
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 14614808321837989432, "golden esquina");
}

/// Dos cercanos, sin tocarlos: se atraen, encajan y se unen.
#[test]
fn golden_se_atraen_y_encajan() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![nodo(0.0, 0.0, 7, 0), nodo(3.4 * paso, 0.0, 2, 1)];
    let mut sim = Sim::nueva(nodos, 900, 600);
    for _ in 0..120 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 13795576928804153778, "golden atraccion");
}

/// Dos de una celda con el sitio más cercano a unas 1,45 pasos: dentro del alcance (1,5), se atraen.
#[test]
fn golden_atraer_a_145_pasos() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![nodo(0.0, 0.0, 1, 0), nodo(2.45 * paso, 0.0, 1, 1)];
    let mut sim = Sim::nueva(nodos, 900, 600);
    for _ in 0..120 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 9772001104518435746, "golden atraer 1,45");
}

/// Dos de una celda con el sitio más cercano a unas 1,55 pasos: fuera del alcance, no se atraen.
#[test]
fn golden_atraer_a_155_pasos() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![nodo(0.0, 0.0, 1, 0), nodo(2.55 * paso, 0.0, 1, 1)];
    let mut sim = Sim::nueva(nodos, 900, 600);
    for _ in 0..120 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 219063145003479509, "golden atraer 1,55");
}

/// El factor de radio vale otra cosa que 1 y cambia a mitad: el paso, y con él las claves, cambian.
#[test]
fn golden_factor_radio_cambiante() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![
        nodo(0.0, 0.0, 7, 0),
        nodo(3.4 * paso, 0.0, 2, 1),
        nodo(-120.0, 60.0, 4, 2),
    ];
    let mut sim = Sim::nueva(nodos, 900, 600);
    sim.fijar_factor(0.5);
    for _ in 0..40 {
        sim.paso(None, None, false);
    }
    sim.fijar_factor(1.8);
    for _ in 0..40 {
        sim.paso(None, None, false);
    }
    sim.fijar_factor(1.0);
    for _ in 0..40 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 4355542813473054080, "golden factor cambiante");
}

/// Con un presupuesto de caché bajo solo en pruebas, la caché se vacía una y otra vez: el resultado
/// es el mismo que sin vaciar.
#[test]
fn golden_vaciado_de_cache() {
    let patron = [3u32, 5, 2, 4, 1, 7];
    let celdas: Vec<u32> = (0..24).map(|i| patron[i % patron.len()]).collect();
    let mut sim = Sim::nueva(colocados(&celdas, 900, 600), 900, 600);
    sim.limitar_cache(8192);
    let desde = [sim.nodos[5].x, sim.nodos[5].y];
    let hasta = [sim.nodos[17].x, sim.nodos[17].y];
    for f in 0..60 {
        sim.paso(Some(5), Some(tramo(desde, hasta, f as f32 / 59.0)), false);
    }
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 9378425919366755238, "golden vaciado cache");
}

/// Con Mayús se lleva la pieza entera (los dos ya unidos) y se suelta.
#[test]
fn golden_mayus_con_pieza() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![
        nodo(0.0, 0.0, 7, 0),
        nodo(3.4 * paso, 0.0, 2, 1),
        nodo(-120.0, 60.0, 4, 2),
    ];
    let mut sim = Sim::nueva(nodos, 900, 600);
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    let desde = [sim.nodos[0].x, sim.nodos[0].y];
    for f in 0..60 {
        sim.paso(Some(0), Some(tramo(desde, [100.0, 50.0], f as f32 / 59.0)), true);
    }
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 13632518303698344747, "golden mayus");
}

/// 24 racimos: uno arrastrado a través de la elipse y soltado.
#[test]
fn golden_24_racimos() {
    let patron = [3u32, 5, 2, 4, 1, 7];
    let celdas: Vec<u32> = (0..24).map(|i| patron[i % patron.len()]).collect();
    let mut sim = Sim::nueva(colocados(&celdas, 900, 600), 900, 600);
    let desde = [sim.nodos[5].x, sim.nodos[5].y];
    let hasta = [sim.nodos[17].x, sim.nodos[17].y];
    for f in 0..120 {
        sim.paso(Some(5), Some(tramo(desde, hasta, f as f32 / 119.0)), false);
    }
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 10604877211099929614, "golden 24");
}

/// 128 racimos a 1920×1080, uno arrastrado: el peor caso, en pocos fotogramas para que en debug
/// tarde poco.
#[test]
fn golden_128_racimos() {
    let patron = [1u32, 3, 5, 2, 4];
    let celdas: Vec<u32> = (0..128).map(|i| patron[i % patron.len()]).collect();
    let mut sim = Sim::nueva(colocados(&celdas, 1920, 1080), 1920, 1080);
    let desde = [sim.nodos[0].x, sim.nodos[0].y];
    let hasta = [sim.nodos[64].x, sim.nodos[64].y];
    for f in 0..16 {
        sim.paso(Some(0), Some(tramo(desde, hasta, f as f32 / 15.0)), false);
    }
    for _ in 0..8 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 1776893619505064817, "golden 128");
}

/// Dos parejas de una celda con el factor cambiante: con una celda, los `pares` son el mismo a
/// cualquier factor, así que solo el paso de la clave distingue un cálculo de otro.
#[test]
fn golden_factor_radio_una_celda() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![
        nodo(0.0, 0.0, 1, 0),
        nodo(2.45 * paso, 0.0, 1, 1),
        nodo(-200.0, 100.0, 1, 2),
        nodo(-200.0 + 2.45 * paso, 100.0, 1, 3),
    ];
    let mut sim = Sim::nueva(nodos, 900, 600);
    sim.fijar_factor(0.5);
    for _ in 0..40 {
        sim.paso(None, None, false);
    }
    sim.fijar_factor(1.8);
    for _ in 0..40 {
        sim.paso(None, None, false);
    }
    sim.fijar_factor(1.0);
    for _ in 0..40 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 16984157715104086483, "golden factor una celda");
}

/// Cuatro racimos de 19 celdas en un cuadrado: piezas grandes que se atraen y encajan.
#[test]
fn golden_piezas_grandes_se_atraen() {
    let paso = super::racimo::CELDA.alto * super::racimo::ANCHO + super::racimo::CELDA.separacion;
    let nodos = vec![
        nodo(-3.0 * paso, 3.0 * paso, 19, 0),
        nodo(3.0 * paso, 3.0 * paso, 19, 1),
        nodo(3.0 * paso, -3.0 * paso, 19, 2),
        nodo(-3.0 * paso, -3.0 * paso, 19, 3),
    ];
    let mut sim = Sim::nueva(nodos, 900, 600);
    for _ in 0..180 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 17243536668822083016, "golden piezas grandes");
}

/// 128 racimos a 1920×1080 con uno arrastrado por encima de otros de la elipse hasta un cuarto
/// de vuelta, y soltado: el arrastrado choca contra otros todo el camino.
#[test]
fn golden_128_arrastre_contra_otros() {
    let patron = [1u32, 3, 5, 2, 4];
    let celdas: Vec<u32> = (0..128).map(|i| patron[i % patron.len()]).collect();
    let mut sim = Sim::nueva(colocados(&celdas, 1920, 1080), 1920, 1080);
    let desde = [sim.nodos[0].x, sim.nodos[0].y];
    let hasta = [sim.nodos[24].x, sim.nodos[24].y];
    for f in 0..48 {
        sim.paso(Some(0), Some(tramo(desde, hasta, f as f32 / 47.0)), false);
    }
    for _ in 0..12 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 9265075216860117628, "golden 128 arrastre");
}

/// Canales que rozan una burbuja ajena, pasan por dentro de otra y salen de piezas pegadas:
/// el enlace de arriba roza la burbuja del medio, y los de los lados unen racimos cercanos.
#[test]
fn golden_canales_rozan_y_pasan() {
    let nodos = vec![
        nodo(-160.0, 0.0, 5, 0),
        nodo(0.0, 22.0, 5, 1),
        nodo(160.0, 0.0, 5, 2),
        nodo(160.0, -95.0, 3, 3),
        nodo(-160.0, -95.0, 3, 4),
    ];
    let mut sim = Sim::nueva(nodos, 900, 600);
    sim.aristas = vec![0, 2, 2, 3, 3, 4, 4, 0];
    for _ in 0..90 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 12951112759778688053, "golden canales");
}

/// Un racimo llevado contra otra pieza y tenido ahí pegado, sin soltarlo hasta el final. Al
/// arrastrarlo sin Mayús, la unión lo encaja en la otra pieza, así que este escenario no vigila
/// `Piezas::fuera`: eso lo vigila `golden_pegado_con_mayus`, donde el tramo sí sale de entre las
/// dos burbujas.
#[test]
fn golden_pegado_a_otra_pieza() {
    let nodos = vec![nodo(0.0, 0.0, 7, 0), nodo(160.0, 0.0, 5, 1), nodo(-160.0, 80.0, 3, 2)];
    let mut sim = Sim::nueva(nodos, 900, 600);
    sim.aristas = vec![1, 2, 2, 0];
    let desde = [sim.nodos[1].x, sim.nodos[1].y];
    for f in 0..30 {
        sim.paso(Some(1), Some(tramo(desde, [58.0, 0.0], f as f32 / 29.0)), false);
    }
    for _ in 0..30 {
        sim.paso(Some(1), Some([58.0, 0.0]), false);
    }
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 2585964942765639402, "golden pegado");
}

/// Cuatro racimos: el de 2 celdas va con Mayús hasta pegarse al de 7, tenido ahí y soltado. Con
/// Mayús no se encaja en la otra pieza, y su tramo al de 4 sale de entre las dos burbujas: aquí
/// `Piezas::fuera` sí decide qué se ve del tramo, y devolver el tramo entero cambia el hash.
#[test]
fn golden_pegado_con_mayus() {
    let nodos = vec![
        nodo(0.0, 0.0, 7, 0),
        nodo(150.0, -60.0, 2, 1),
        nodo(250.0, -13.7, 4, 2),
        nodo(60.0, 150.0, 10, 3),
    ];
    let mut sim = Sim::nueva(nodos, 900, 600);
    sim.aristas = vec![3, 0, 0, 1, 1, 2];
    let desde = [sim.nodos[1].x, sim.nodos[1].y];
    for f in 0..30 {
        sim.paso(Some(1), Some(tramo(desde, [39.8, -9.8], f as f32 / 29.0)), true);
    }
    for _ in 0..30 {
        sim.paso(Some(1), Some([39.8, -9.8]), true);
    }
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 8025857150800167297, "golden pegado con mayus");
}

/// 128 racimos desde el arranque, sin tocar nada, hasta pasado el pico de la atracción: el
/// escenario de 128 de arriba solo corre 24 fotogramas con un arrastre y no llega a donde las
/// piezas grandes se atraen.
#[test]
fn golden_128_arranque() {
    let patron = [1u32, 3, 5, 2, 4];
    let celdas: Vec<u32> = (0..128).map(|i| patron[i % patron.len()]).collect();
    let mut sim = Sim::nueva(colocados(&celdas, 1920, 1080), 1920, 1080);
    for _ in 0..240 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 12680240472695471305, "golden 128 arranque");
}

/// 128 racimos ya asentados y quietos, y después, cada uno por separado, un cambio de cada
/// entrada de la que depende `unir`, con fotogramas quietos tras cada cambio: un nodo movido un
/// ulp, las celdas de uno, el número de nodos, el factor de radio, la vista, empezar un arrastre,
/// soltarlo, arrastrar con Mayús y pasar a arrastrar sin Mayús, y el `dt`.
#[test]
fn golden_reposo_e_interrupciones_128() {
    let patron = [1u32, 3, 5, 2, 4];
    let celdas: Vec<u32> = (0..128).map(|i| patron[i % patron.len()]).collect();
    let mut sim = Sim::nueva(colocados(&celdas, 1920, 1080), 1920, 1080);
    // el arranque y el asentamiento: al final la escena está quieta
    for _ in 0..270 {
        sim.paso(None, None, false);
    }
    // un nodo movido un ulp
    sim.nodos[5].x = f32::from_bits(sim.nodos[5].x.to_bits().wrapping_add(1));
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    // las celdas de un nodo (su radio no lo lee `unir`: se queda como está)
    sim.nodos[7].celdas = 0;
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    // el número de nodos, y de vuelta (con tiempo a que la escena se asiente otra vez)
    sim.escena.cuenta_nodos = 127;
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    sim.escena.cuenta_nodos = 128;
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    // el factor de radio, y de vuelta
    sim.fijar_factor(2.0);
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    sim.fijar_factor(1.0);
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    // la vista, y de vuelta
    sim.escena.centro_x += 37.0;
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    sim.escena.centro_x -= 37.0;
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    // empezar un arrastre sin Mayús con uno que está en una pieza (al empezar sale de ella),
    // tenido en el sitio, y soltarlo
    let piezas0 = sim.union.piezas(128);
    let k = (0..128)
        .find(|&k| piezas0[k] != k as u32)
        .expect("hay una pieza con más de un racimo");
    let en_k = [sim.nodos[k].x, sim.nodos[k].y];
    for _ in 0..30 {
        sim.paso(Some(k), Some(en_k), false);
    }
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    // arrastrar con Mayús a otro que está en una pieza, pasar a sin Mayús y soltar; y ya
    // soltado, otra vez con Mayús moviendo la vista mientras tanto
    let piezas1 = sim.union.piezas(128);
    let k2 = (0..128)
        .find(|&j| piezas1[j] != j as u32 && j != k)
        .unwrap_or_else(|| (0..128).find(|&j| piezas1[j] != j as u32).expect("hay una pieza"));
    let en_k2 = [sim.nodos[k2].x, sim.nodos[k2].y];
    for _ in 0..30 {
        sim.paso(Some(k2), Some(en_k2), true);
    }
    // pasar a arrastrarlo sin Mayús, tenido en el sitio (al pasar sale de su pieza), y soltar
    for _ in 0..30 {
        sim.paso(Some(k2), Some(en_k2), false);
    }
    for _ in 0..60 {
        sim.paso(None, None, false);
    }
    // arrastrarlo otra vez con Mayús y mover la vista mientras tanto: la pieza entera tiene
    // que seguir dentro. Con la vista movida no se le pone el ratón encima: se queda donde
    // la deja dentro de la vista nueva.
    let en_k3 = [sim.nodos[k2].x, sim.nodos[k2].y];
    for _ in 0..30 {
        sim.paso(Some(k2), Some(en_k3), true);
    }
    sim.escena.centro_x += 2000.0;
    for _ in 0..30 {
        sim.paso(Some(k2), None, true);
    }
    sim.escena.centro_x -= 2000.0;
    for _ in 0..60 {
        sim.paso(Some(k2), None, true);
    }
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    // el dt: cero y el doble, y de vuelta al de siempre
    sim.dt_forzado = Some(0.0);
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    sim.dt_forzado = Some(1.0 / 30.0);
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    sim.dt_forzado = None;
    for _ in 0..30 {
        sim.paso(None, None, false);
    }
    assert_eq!(sim.hash, 7234517814586355463, "golden reposo");
}
