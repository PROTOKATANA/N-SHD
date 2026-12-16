//! La frontera con la GPU (C++), por cxx. Los cbuffers son estructuras compartidas: cxx los genera
//! iguales en los dos lenguajes y Rust los rellena en su sitio, sin bytes ni firmas escritas dos
//! veces. El lado C++ lo genera `build.rs` y lo compila quien integra `nucleo/`. Todo se llama desde
//! el hilo que pinta.

use super::camara::camara_de;
use super::choque::{ChoqueRacimos, choque_racimos};
use super::liquido::rellenar_liquido_en_camara as rellenar_liquido;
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
        /// Un hueco de la vista, en mundo (x0, y0, x1, y1): una parte de ella que no se ve (la muesca
        /// de una ventana). Ninguna burbuja de racimo ni canal entra en él (los nodos sin celdas no
        /// chocan, tampoco con él). Solo con vista (`ancho` y `alto`), y en una esquina de ella (tocando
        /// dos bordes): un hueco en medio puede dejar dentro una pieza que lo rodea. Vacío (x1 <= x0 o
        /// y1 <= y0), sin hueco: desde C++, la escena se inicializa (`Escena{}`) para que no quede basura.
        hueco: [f32; 4],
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
        /// rgb, y en a el radio (mundo) de su racimo, envuelto en su burbuja; 0, sin racimo: un círculo.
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

    /// El cbuffer «Racimos»: los hexágonos de todos los nodos, en mundo. Lo leen la pintura de los
    /// racimos y el líquido, que los envuelve en su burbuja.
    struct RacimosGpu {
        /// El alto de una celda (de punta a punta), su ancho, el radio de sus esquinas y la apotema de
        /// una celda pegada a sus vecinas (la de la burbuja).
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

        /// Lo que guardan los racimos de un fotograma al siguiente: las celdas de cada forma.
        type EstadoRacimos;

        fn estado_racimos() -> Box<EstadoRacimos>;

        /// Rellena `racimos` con los hexágonos de cada nodo, alrededor de él. False si no hay
        /// ninguno.
        fn rellenar(self: &mut EstadoRacimos, escena: &Escena, nodos: &[Nodo], racimos: &mut RacimosGpu) -> bool;

        /// Lo que cubre un racimo de `celdas` desde su centro (mundo): hasta la punta más lejana.
        fn radio_racimo(celdas: u32) -> f32;

        /// Lo que guarda el choque de los racimos de un fotograma al siguiente.
        type ChoqueRacimos;

        fn choque_racimos() -> Box<ChoqueRacimos>;

        /// Aparta los racimos que se superponen (`choque`). `arrastrado`, el índice + 1 del que lleva
        /// el cursor; 0, ninguno. `piezas`, las de `UnionRacimos::piezas`: se apartan piezas enteras.
        /// Lo que no se arrastra y asoma por un borde retrocede durante `dt` segundos. True si
        /// quedaron sin superponerse.
        fn separar(
            self: &mut ChoqueRacimos,
            escena: &Escena,
            nodos: &mut [Nodo],
            arrastrado: u32,
            piezas: &[u32],
            dt: f32,
        ) -> bool;

        /// Las uniones de los racimos de un fotograma al siguiente.
        type UnionRacimos;

        fn union_racimos() -> Box<UnionRacimos>;

        /// La pieza de cada uno de los `n` primeros racimos: el número de su primer racimo.
        fn piezas(self: &UnionRacimos, n: u32) -> Vec<u32>;

        /// Las piezas como se ven, para el líquido: con el arrastrado ya en la pieza a la que está
        /// encajado en `nodos`, aunque no se una hasta soltarlo. Con los nodos tras el choque.
        fn piezas_vistas(self: &mut UnionRacimos, escena: &Escena, nodos: &[Nodo]) -> Vec<u32>;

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

pub use ffi::{CamaraGpu, Escena, LiquidoGpu, Nodo, RacimosGpu};

/// Ver el puente.
fn max_racimos() -> u32 {
    MAX_RACIMOS as u32
}

const _: () = assert!(size_of::<CamaraGpu>() == 48);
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
