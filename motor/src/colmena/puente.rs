//! La frontera con la GPU (C++), por cxx. Los cbuffers son estructuras compartidas: cxx los genera
//! iguales en los dos lenguajes y Rust los rellena en su sitio, sin bytes ni firmas escritas dos
//! veces. El lado C++ lo genera `build.rs` y lo compila quien integra `nucleo/`. Todo se llama desde
//! el hilo que pinta.

use super::camara::camara_de;
use super::choque::{ChoqueRacimos, choque_racimos};
use super::gota::{EstadoGota, desc_gota, estado_gota};
use super::liquido::{max_gotas, rellenar_liquido_en_camara as rellenar_liquido};
use super::racimo::{EstadoRacimos, MAX_RACIMOS, estado_racimos, radio_racimo};
use super::union::{UnionRacimos, union_racimos};

#[cxx::bridge(namespace = "shd::colmena")]
mod ffi {
    /// Un nodo ya colocado, en unidades de mundo: un racimo de `celdas` hexágonos.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Nodo {
        x: f32,
        y: f32,
        /// Lo que cubre su racimo desde su centro (`radio_racimo`): con él se agarra y se choca.
        radio: f32,
        /// 0xRRGGBBAA.
        rgba: u32,
        /// Los hexágonos de su racimo; 0, un nodo sin racimo, como uno de nodos.
        celdas: u32,
    }

    /// Lo que los shaders necesitan de la escena de un fotograma.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct Escena {
        /// Coordenada de mundo en el centro de la vista.
        centro_x: f32,
        centro_y: f32,
        /// Píxeles por unidad de mundo.
        escala: f32,
        /// Radio que se ve / radio del mundo: los topes de zoom.
        factor_radio: f32,
        cuenta_nodos: u32,
        /// Índice del nodo resaltado + 1; 0 = ninguno.
        resaltado: u32,
        /// Veces que se pulsó una gota. Sin efecto: la pulsación era parte del flujo, que se quitó.
        pulsos: u32,
        /// Tamaño de la vista en píxeles, para sus bordes; 0, sin bordes.
        ancho: u32,
        alto: u32,
    }

    /// El cbuffer «Camara» que comparten las pasadas.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct CamaraGpu {
        /// (sx, sy, tx, ty): de mundo a NDC.
        transform: [f32; 4],
        /// (x0, y0, x1, y1): la caja del líquido en mundo.
        caja: [f32; 4],
        /// (resaltado, factor de radio, 0, 0).
        extra: [f32; 4],
    }

    /// El cbuffer «Liquido», con la misma disposición que en el shader.
    struct LiquidoGpu {
        /// gota, cuello, fusión, opacidad.
        forma: [f32; 4],
        /// oscurecer, nodos, enlaces, filas de la rejilla.
        cuenta: [f32; 4],
        /// x0, y0, lado de celda (mundo), columnas.
        rejilla: [f32; 4],
        /// x, y, radio que se ve (mundo), su pieza (el número de su primer racimo): las gotas de una
        /// misma pieza se funden en una burbuja.
        nodos: [[f32; 4]; 256],
        /// rgb, y en a el radio (mundo) de la rejilla de su gota; 0, sin gota: un círculo.
        colores: [[f32; 4]; 256],
        /// Dos enlaces por elemento.
        aristas: [[u32; 4]; 256],
        /// Por celda: inicio (16 bits bajos) y cuántos (16 altos).
        celdas: [[u32; 4]; 256],
        /// Dos índices de 16 bits por uint: nodo i, o enlace nodos + e.
        indices: [[u32; 4]; 3068],
        /// Lo que asoma el anillo alrededor de cada gota (radios), el radio del enlace (mundo, el grosor
        /// de los tubos, el mismo para todos), 0, 0.
        anillo: [f32; 4],
    }

    /// El cbuffer «Gota». Lo que no sea `centro` va relativo al centro del nodo y en múltiplos de su
    /// radio: en esas unidades vive el líquido.
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    struct GotaGpu {
        /// dt de cada subpaso (s), tiempo (s), 0, semilla.
        paso: [f32; 4],
        /// Lo que tira el arrastre del borde (x, y), la apotema de las celdas ajenas (radios, pegadas),
        /// cuántas celdas ajenas.
        inercia: [f32; 4],
        /// Ancla, freno del ancla, lo que vuelve cada partícula a su sitio en el racimo y lo que frena
        /// esa vuelta (el cuerpo blando).
        fuerzas: [f32; 4],
        /// Cohesión, viscosidad, velocidad máxima, 0.
        superficie: [f32; 4],
        /// Los bordes de la vista: x0, y0, x1, y1.
        bordes: [f32; 4],
        /// El nodo en el mundo: x, y, radio que se ve; lo que tira la forma del líquido que sale.
        centro: [f32; 4],
        /// Las celdas de los otros racimos más cerca de las suyas: x, y (radios), los lados por los
        /// que tocan otra celda ajena (bits, de 60 en 60 grados desde +x), 0. Su forma
        /// de verdad, hexágonos pegados, con los que choca el líquido.
        ajenas: [[f32; 4]; 32],
        /// Empujones: de dónde vienen (x, y), su fuerza (radios/s²), 0.
        contactos: [[f32; 4]; 4],
        /// Subpasos de este fotograma, lo que duró el fotograma (s), 0, 0.
        ritmo: [f32; 4],
        /// La forma de la gota, la de su racimo: celdas, la apotema de cada una (radios, las
        /// celdas pegadas, sin separación), su ρ² medio (`rho2_medio`; sin celdas, el del disco), 0.
        racimo: [f32; 4],
        /// Los centros de sus celdas (radios), dos por elemento: (x0, y0, x1, y1).
        celdas: [[f32; 4]; 32],
        /// Los hexágonos que se pintan (con su separación): alto, ancho y radio de sus esquinas
        /// (radios), y lo que se deforman con la gota (en reposo, 0: sólidos).
        hexagono: [f32; 4],
        /// El color de sus hexágonos: rgba, de 0 a 1.
        color: [f32; 4],
    }

    /// Lo que fija el tamaño de la simulación: va en el HLSL.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct DescGota {
        particulas: u32,
        /// Lo más que da un fotograma: cada subpaso dura siempre lo mismo.
        subpasos: u32,
        /// Iteraciones de la presión por subpaso: impares.
        iteraciones: u32,
        /// Lado de la rejilla de vecinos: una potencia de 2.
        lado_vecinos: u32,
        /// Lado del campo que se pinta.
        lado_campo: u32,
        /// Alcance de cada partícula, en radios.
        alcance: f32,
        /// Lo que mide el campo desde el centro, en radios.
        vista: f32,
    }

    /// El cbuffer «Racimos»: los hexágonos de todos los nodos, en mundo. Lo leen la pintura de los
    /// racimos y el líquido, que los rodea con su forma.
    struct RacimosGpu {
        /// El alto de una celda (de punta a punta), su ancho, el radio de sus esquinas, 0.
        forma: [f32; 4],
        /// Celdas, racimos, 0, 0.
        cuenta: [f32; 4],
        /// El color de cada racimo: rgba, de 0 a 1.
        colores: [[f32; 4]; 128],
        /// La primera celda de cada racimo y cuántas: inicio, cuantas, 0, 0.
        racimos: [[u32; 4]; 128],
        /// Cada celda: su centro (x, y), su racimo, 0.
        celdas: [[f32; 4]; 512],
    }

    extern "Rust" {
        /// La cámara de la escena para una textura de `ancho` × `alto` px, con el centro de la
        /// cámara en el de la textura. La caja la pone el líquido.
        fn camara_de(escena: &Escena, ancho: u32, alto: u32) -> CamaraGpu;

        /// Rellena `liquido` con los nodos, los pares de aristas, aplanados, y la pieza de cada nodo
        /// (`UnionRacimos::piezas`; vacío, cada uno la suya), y pone en
        /// `camara.caja` la del líquido en mundo, con el margen de la gota y la fusión. False si no
        /// hay nodos, o algo no es finito. Sin rejilla, una sola celda con la lista completa.
        fn rellenar_liquido(
            escena: &Escena,
            nodos: &[Nodo],
            aristas: &[u32],
            piezas: &[u32],
            liquido: &mut LiquidoGpu,
            camara: &mut CamaraGpu,
            con_rejilla: bool,
        ) -> bool;

        /// El reloj y lo que choca con la gota, de un fotograma al siguiente.
        type EstadoGota;

        fn estado_gota() -> Box<EstadoGota>;

        /// Rellena `g` para la gota del nodo `indice` (desde 0) en el fotograma de `escena`. `ahora`:
        /// segundos de un reloj monótono. False si ese nodo no está o no es finito.
        fn rellenar(
            self: &mut EstadoGota,
            escena: &Escena,
            nodos: &[Nodo],
            indice: u32,
            ahora: f64,
            g: &mut GotaGpu,
        ) -> bool;

        fn desc_gota() -> DescGota;

        /// Las gotas que el líquido rodea con su anillo: una distancia por gota.
        fn max_gotas() -> u32;

        /// Las formas de los racimos ya tejidas, de un fotograma al siguiente.
        type EstadoRacimos;

        fn estado_racimos() -> Box<EstadoRacimos>;

        /// Rellena `racimos` con los hexágonos de cada nodo, alrededor de su centro. False si no hay
        /// ninguno.
        fn rellenar(self: &mut EstadoRacimos, escena: &Escena, nodos: &[Nodo], racimos: &mut RacimosGpu) -> bool;

        /// Lo que cubre un racimo de `celdas` desde su centro (mundo): hasta la punta más lejana.
        fn radio_racimo(celdas: u32) -> f32;

        /// Lo que guarda el choque de los racimos de un fotograma al siguiente.
        type ChoqueRacimos;

        fn choque_racimos() -> Box<ChoqueRacimos>;

        /// Aparta los racimos que se superponen (`choque`). `arrastrado`, el índice + 1 del que lleva
        /// el cursor; 0, ninguno. `piezas`, las de `UnionRacimos::piezas`: se apartan piezas enteras.
        /// True si quedaron sin superponerse.
        fn separar(
            self: &mut ChoqueRacimos,
            escena: &Escena,
            nodos: &mut [Nodo],
            arrastrado: u32,
            piezas: &[u32],
        ) -> bool;

        /// Las uniones de los racimos de un fotograma al siguiente.
        type UnionRacimos;

        fn union_racimos() -> Box<UnionRacimos>;

        /// La pieza de cada uno de los `n` primeros racimos: el número de su primer racimo.
        fn piezas(self: &UnionRacimos, n: u32) -> Vec<u32>;

        /// Las piezas como se ven, para el líquido: con el arrastrado ya en la pieza a la que está
        /// encajado, aunque no se una hasta soltarlo.
        fn piezas_vistas(self: &UnionRacimos, n: u32) -> Vec<u32>;

        /// Atrae, encaja y une los racimos que se acercan; el arrastrado, recolocado de encaje en
        /// encaje y unido al soltarlo, o con su pieza si `pieza` (Mayús). Tras
        /// `dt` segundos (`union`). `arrastrado`, el índice + 1 del que lleva el cursor; 0, ninguno.
        /// True si movió alguno. Va antes que `separar`.
        fn unir(
            self: &mut UnionRacimos,
            escena: &Escena,
            nodos: &mut [Nodo],
            arrastrado: u32,
            pieza: bool,
            dt: f32,
        ) -> bool;

        /// Los racimos que caben: los nodos que pasan de aquí no tienen racimo.
        fn max_racimos() -> u32;
    }
}

pub use ffi::{CamaraGpu, DescGota, Escena, GotaGpu, LiquidoGpu, Nodo, RacimosGpu};

/// Ver el puente.
fn max_racimos() -> u32 {
    MAX_RACIMOS as u32
}

const _: () = assert!(size_of::<CamaraGpu>() == 48);
// paso, inercia, fuerzas, superficie, bordes, centro; ajenas; contactos; ritmo, racimo; celdas;
// hexagono, color
const _: () = assert!(size_of::<GotaGpu>() == 6 * 16 + 32 * 16 + 4 * 16 + 2 * 16 + 32 * 16 + 2 * 16);
const _: () = assert!(size_of::<LiquidoGpu>() == 48 + 256 * 16 * 3 + 1024 * 4 + 24544 * 2 + 16);
const _: () = assert!(size_of::<LiquidoGpu>() <= 65536, "un cbuffer mide como mucho 64 KiB");
const _: () = assert!(size_of::<RacimosGpu>() == 32 + 128 * 16 * 2 + 512 * 16);
const _: () = assert!(
    MAX_RACIMOS == 128 && super::racimo::MAX_CELDAS == 512,
    "los del cbuffer"
);

impl LiquidoGpu {
    /// A ceros, en el montón: mide casi 64 KiB. `[T; 256]` no tiene `Default`.
    pub fn vacio() -> Box<Self> {
        Box::new(Self {
            forma: [0.0; 4],
            cuenta: [0.0; 4],
            rejilla: [0.0; 4],
            nodos: [[0.0; 4]; 256],
            colores: [[0.0; 4]; 256],
            aristas: [[0; 4]; 256],
            celdas: [[0; 4]; 256],
            indices: [[0; 4]; 3068],
            anillo: [0.0; 4],
        })
    }
}

impl RacimosGpu {
    /// A ceros, en el montón. `[T; 512]` no tiene `Default`.
    pub fn vacio() -> Box<Self> {
        Box::new(Self {
            forma: [0.0; 4],
            cuenta: [0.0; 4],
            colores: [[0.0; 4]; 128],
            racimos: [[0; 4]; 128],
            celdas: [[0.0; 4]; 512],
        })
    }
}
