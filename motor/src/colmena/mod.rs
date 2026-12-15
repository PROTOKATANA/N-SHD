//! La lógica de los shaders de la colmena: racimos de hexágonos, cada uno una gelatina envuelta en su
//! burbuja, unidos por canales de líquido:
//!
//! - [`camara`]: el cbuffer que comparten las pasadas, y la vista.
//! - [`racimo`]: la forma de cada racimo y el cbuffer de sus celdas, deformadas con su gelatina.
//! - [`gelatina`]: el cuerpo blando de cada racimo (shape matching): se aplasta al chocar, tiembla al
//!   moverlo y en reposo vuelve a su forma.
//! - [`liquido`]: las burbujas y los canales como un líquido, con su red y su rejilla de culling.
//! - [`union`] y [`choque`]: los racimos se atraen, encajan como piezas y no se superponen.
//!
//! La escena la pone quien integra: un grafo, o cualquier lista de nodos y enlaces.

pub mod camara;
pub mod choque;
pub mod gelatina;
pub mod liquido;
pub mod puente;
pub mod racimo;
pub mod union;

/// 0xRRGGBBAA, de 0 a 1.
fn color_rgba(rgba: u32) -> [f32; 4] {
    [
        ((rgba >> 24) & 255) as f32 / 255.0,
        ((rgba >> 16) & 255) as f32 / 255.0,
        ((rgba >> 8) & 255) as f32 / 255.0,
        (rgba & 255) as f32 / 255.0,
    ]
}
