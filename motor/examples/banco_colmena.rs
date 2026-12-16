//! Banco de la colmena: µs por fotograma de cada etapa, sin dependencias nuevas.
//! Uso: `cargo run --release --offline --example banco_colmena`, con BANCO_FRAMES para
//! alargar los fotogramas y BANCO_SOLO para correr un solo escenario: `transitorio128` (el
//! transitorio de 128 fotograma a fotograma), `asentado128` (los 128 ya asentados, con el
//! `dt` fijo) o `asentado128-reloj` (los mismos, con un `dt` que cambia de bits en cada
//! fotograma como el de un reloj), y `peor`, `grandes` o `tipico`. Sin BANCO_SOLO corren
//! `peor`, `grandes` y `tipico`.
//! Imprime media, p50, p99 y máximo por fotograma, separando el transitorio (los primeros 240
//! fotogramas, un ciclo entero de arrastre, que llena la caché de ranuras) del asentado.

use std::hint::black_box;
use std::time::Instant;

use shd::colmena::camara::camara_de;
use shd::colmena::choque::choque_racimos;
use shd::colmena::liquido::rellenar_liquido_en_camara;
use shd::colmena::puente::{Escena, LiquidoGpu, Nodo, RacimosGpu};
use shd::colmena::racimo::{estado_racimos, radio_racimo};
use shd::colmena::union::union_racimos;

const COLORES: [u32; 6] = [
    0x89b4_faff,
    0xf38b_a8ff,
    0xa6e3_a1ff,
    0xf9e2_afff,
    0xcba6_f7ff,
    0xfab3_87ff,
];

const TRANSITORIO: usize = 240;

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
            Nodo {
                x: rx * a.cos(),
                y: ry * a.sin(),
                radio: radio_racimo(c),
                rgba: COLORES[i % 6],
                celdas: c,
            }
        })
        .collect()
}

fn percentil(ordenados: &[u64], p: usize) -> u64 {
    if ordenados.is_empty() {
        return 0;
    }
    let k = (p * ordenados.len()).div_ceil(100).max(1);
    ordenados[k - 1]
}

fn resumen(nombre: &str, muestras: &[u64]) {
    if muestras.is_empty() {
        println!("  {nombre}: sin muestras");
        return;
    }
    let mut o: Vec<u64> = muestras.to_vec();
    o.sort_unstable();
    let media = o.iter().sum::<u64>() as f64 / o.len() as f64 / 1000.0;
    println!(
        "  {nombre}: media {:.1} p50 {:.1} p99 {:.1} max {:.1} us/fotograma ({} fotogramas)",
        media,
        percentil(&o, 50) as f64 / 1000.0,
        percentil(&o, 99) as f64 / 1000.0,
        o.last().copied().unwrap_or(0) as f64 / 1000.0,
        o.len()
    );
}

/// En dos grupos, para que se fundan en dos piezas grandes que se atraen entre sí.
fn colocados_dos_grupos(celdas: &[u32]) -> Vec<Nodo> {
    let mitad = celdas.len() / 2;
    celdas
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let (g, j) = if i < mitad { (0, i) } else { (1, i - mitad) };
            let n = if g == 0 { mitad } else { celdas.len() - mitad } as f32;
            let a = std::f32::consts::TAU * j as f32 / n;
            let cx = if g == 0 { -190.0 } else { 190.0 };
            Nodo {
                x: cx + 140.0 * a.cos(),
                y: 110.0 * a.sin(),
                radio: radio_racimo(c),
                rgba: COLORES[i % 6],
                celdas: c,
            }
        })
        .collect()
}

fn correr(nombre: &str, celdas: &[u32], ancho: u32, alto: u32, frames: usize) {
    correr_con(nombre, colocados(celdas, ancho, alto), ancho, alto, frames, true);
}

/// Sin arrastre: las piezas se atraen solas.
fn correr_quieto(nombre: &str, nodos: Vec<Nodo>, ancho: u32, alto: u32, frames: usize) {
    correr_con(nombre, nodos, ancho, alto, frames, false);
}

fn correr_con(nombre: &str, nodos_in: Vec<Nodo>, ancho: u32, alto: u32, frames: usize, arrastra: bool) {
    let mut nodos = nodos_in;
    let n = nodos.len();
    let mut aristas = Vec::new();
    for i in 0..n.saturating_sub(1) {
        aristas.push(i as u32);
        aristas.push(i as u32 + 1);
    }
    let escena = Escena {
        escala: 1.5,
        factor_radio: 1.0,
        cuenta_nodos: n as u32,
        ancho,
        alto,
        ..Escena::default()
    };
    let mut union = union_racimos();
    let mut choque = choque_racimos();
    let mut estado = estado_racimos();
    let desde = [nodos[0].x, nodos[0].y];
    let hasta = [nodos[n / 2].x, nodos[n / 2].y];
    let etapas = [
        "unir",
        "piezas",
        "separar",
        "piezas_vistas",
        "liquido",
        "racimos",
        "total",
    ];
    // ns por fotograma y etapa (la última, el total del fotograma)
    let mut tiempos: Vec<[u64; 7]> = Vec::with_capacity(frames);
    let mut sink = 0f32;
    let arrastrado: u32 = if arrastra { 1 } else { 0 };
    for f in 0..frames {
        if arrastra {
            let ciclo = (f % 240) as f32 / 120.0;
            let t = if ciclo < 1.0 { ciclo } else { 2.0 - ciclo };
            nodos[0].x = desde[0] + (hasta[0] - desde[0]) * t;
            nodos[0].y = desde[1] + (hasta[1] - desde[1]) * t;
        }
        let mut fila = [0u64; 7];
        let mut marca = Instant::now();
        black_box(union.unir(&escena, &mut nodos, arrastrado, false, 1.0 / 60.0));
        fila[0] = marca.elapsed().as_nanos() as u64;
        marca = Instant::now();
        let piezas = black_box(union.piezas(n as u32));
        fila[1] = marca.elapsed().as_nanos() as u64;
        marca = Instant::now();
        black_box(choque.separar(&escena, &mut nodos, arrastrado, &piezas, 1.0 / 60.0));
        fila[2] = marca.elapsed().as_nanos() as u64;
        marca = Instant::now();
        let vistas = black_box(union.piezas_vistas(&escena, &nodos));
        fila[3] = marca.elapsed().as_nanos() as u64;
        marca = Instant::now();
        let mut camara = camara_de(&escena, ancho, alto);
        let mut liquido = LiquidoGpu::vacio();
        black_box(rellenar_liquido_en_camara(
            &escena,
            &nodos,
            &aristas,
            &vistas,
            &mut liquido,
            &mut camara,
            true,
        ));
        fila[4] = marca.elapsed().as_nanos() as u64;
        marca = Instant::now();
        let mut racimos = RacimosGpu::vacio();
        black_box(estado.rellenar(&escena, &nodos, &mut racimos));
        fila[5] = marca.elapsed().as_nanos() as u64;
        fila[6] = fila[..6].iter().sum();
        tiempos.push(fila);
        sink += nodos[0].x;
    }
    println!("{nombre}: {} racimos, {frames} fotogramas (sink {:.1})", n, sink);
    for (fase, rango) in [
        ("transitorio", 0..TRANSITORIO.min(tiempos.len())),
        ("asentado", TRANSITORIO.min(tiempos.len())..tiempos.len()),
    ] {
        println!(" {fase}:");
        for (e, nombre_etapa) in etapas.iter().enumerate() {
            let muestras: Vec<u64> = tiempos[rango.clone()].iter().map(|f| f[e]).collect();
            resumen(&format!("{nombre_etapa} [{fase}]"), &muestras);
        }
    }
}

fn huella(nodos: &[Nodo]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for n in nodos {
        for v in [n.x.to_bits(), n.y.to_bits(), n.celdas] {
            for b in v.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    h
}

/// El transitorio de 128 sin arrastre, fotograma a fotograma: cuánto tarda `unir`, si mueve y si
/// los nodos cambian en `unir` y en el fotograma entero. Para ver los fotogramas del pico y si la
/// escena llega a estar quieta.
fn correr_transitorio128(frames: usize) {
    let patron = [1u32, 3, 5, 2, 4];
    let celdas: Vec<u32> = (0..128).map(|i| patron[i % patron.len()]).collect();
    let mut nodos = colocados(&celdas, 1920, 1080);
    let n = nodos.len();
    let mut aristas = Vec::new();
    for i in 0..n.saturating_sub(1) {
        aristas.push(i as u32);
        aristas.push(i as u32 + 1);
    }
    let escena = Escena {
        escala: 1.5,
        factor_radio: 1.0,
        cuenta_nodos: n as u32,
        ancho: 1920,
        alto: 1080,
        ..Escena::default()
    };
    let mut union = union_racimos();
    let mut choque = choque_racimos();
    let mut estado = estado_racimos();
    let mut unir_ns: Vec<u64> = Vec::with_capacity(frames);
    for f in 0..frames {
        let antes = huella(&nodos);
        let marca = Instant::now();
        let movio = union.unir(&escena, &mut nodos, 0, false, 1.0 / 60.0);
        let ns = marca.elapsed().as_nanos() as u64;
        unir_ns.push(ns);
        let tras_unir = huella(&nodos);
        let piezas = union.piezas(n as u32);
        let junto = choque.separar(&escena, &mut nodos, 0, &piezas, 1.0 / 60.0);
        let vistas = union.piezas_vistas(&escena, &nodos);
        let mut camara = camara_de(&escena, 1920, 1080);
        let mut liquido = LiquidoGpu::vacio();
        black_box(rellenar_liquido_en_camara(
            &escena,
            &nodos,
            &aristas,
            &vistas,
            &mut liquido,
            &mut camara,
            true,
        ));
        let mut racimos = RacimosGpu::vacio();
        black_box(estado.rellenar(&escena, &nodos, &mut racimos));
        let tras_fotograma = huella(&nodos);
        println!(
            "F {} unir_ns {} movio {} junto {} cambio_unir {} cambio_fotograma {} huella {}",
            f + 1,
            ns,
            u8::from(movio),
            u8::from(junto),
            u8::from(tras_unir != antes),
            u8::from(tras_fotograma != antes),
            tras_fotograma
        );
    }
    for (fase, rango) in [
        ("transitorio", 0..TRANSITORIO.min(unir_ns.len())),
        ("asentado", TRANSITORIO.min(unir_ns.len())..unir_ns.len()),
    ] {
        resumen(&format!("unir [{fase}]"), &unir_ns[rango]);
    }
}

/// Los 128 sin arrastre hasta que se asientan, y después cuánto tarda `unir` en los
/// fotogramas quietos: con el `dt` fijo de siempre, o con uno que cambia de bits en cada
/// fotograma como el que sale de un reloj (un ulp arriba en los fotogramas impares,
/// determinista). El fotograma entero corre como en el visor para que la escena se asiente
/// igual; solo se mide `unir` y solo tras el transitorio.
fn correr_asentado128(de_reloj: bool, frames: usize) {
    let patron = [1u32, 3, 5, 2, 4];
    let celdas: Vec<u32> = (0..128).map(|i| patron[i % patron.len()]).collect();
    let mut nodos = colocados(&celdas, 1920, 1080);
    let n = nodos.len();
    let mut aristas = Vec::new();
    for i in 0..n.saturating_sub(1) {
        aristas.push(i as u32);
        aristas.push(i as u32 + 1);
    }
    let escena = Escena {
        escala: 1.5,
        factor_radio: 1.0,
        cuenta_nodos: n as u32,
        ancho: 1920,
        alto: 1080,
        ..Escena::default()
    };
    let mut union = union_racimos();
    let mut choque = choque_racimos();
    let mut estado = estado_racimos();
    let dt_base = (1.0f32 / 60.0).to_bits();
    let mut unir_ns: Vec<u64> = Vec::with_capacity(frames.saturating_sub(TRANSITORIO));
    for f in 0..frames {
        let dt = if de_reloj {
            f32::from_bits(dt_base + (f as u32 % 2))
        } else {
            1.0 / 60.0
        };
        let marca = Instant::now();
        black_box(union.unir(&escena, &mut nodos, 0, false, dt));
        let ns = marca.elapsed().as_nanos() as u64;
        if f >= TRANSITORIO {
            unir_ns.push(ns);
        }
        let piezas = union.piezas(n as u32);
        black_box(choque.separar(&escena, &mut nodos, 0, &piezas, dt));
        let vistas = union.piezas_vistas(&escena, &nodos);
        let mut camara = camara_de(&escena, 1920, 1080);
        let mut liquido = LiquidoGpu::vacio();
        black_box(rellenar_liquido_en_camara(
            &escena,
            &nodos,
            &aristas,
            &vistas,
            &mut liquido,
            &mut camara,
            true,
        ));
        let mut racimos = RacimosGpu::vacio();
        black_box(estado.rellenar(&escena, &nodos, &mut racimos));
    }
    println!(
        "asentado128{}: 128 racimos, {} fotogramas asentados medidos",
        if de_reloj { " con dt de reloj" } else { " con dt fijo" },
        unir_ns.len()
    );
    resumen("unir [asentado]", &unir_ns);
}

fn main() {
    let frames: usize = std::env::var("BANCO_FRAMES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(600);
    let patron128 = [1u32, 3, 5, 2, 4];
    let celdas128: Vec<u32> = (0..128).map(|i| patron128[i % patron128.len()]).collect();
    let solo = std::env::var("BANCO_SOLO").unwrap_or_default();
    if solo == "transitorio128" {
        correr_transitorio128(frames.max(600));
    }
    if solo == "asentado128" {
        correr_asentado128(false, frames.max(600));
    }
    if solo == "asentado128-reloj" {
        correr_asentado128(true, frames.max(600));
    }
    if solo.is_empty() || solo == "peor" {
        correr("peor (128, uno arrastrado)", &celdas128, 1920, 1080, frames);
    }
    if solo.is_empty() || solo == "grandes" {
        correr_quieto(
            "piezas grandes (128 en dos grupos)",
            colocados_dos_grupos(&celdas128),
            1920,
            1080,
            frames,
        );
    }
    if solo.is_empty() || solo == "tipico" {
        correr("tipico (6, uno arrastrado)", &[5, 3, 10, 7, 2, 4], 900, 600, frames);
    }
}
