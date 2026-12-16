//! El cbuffer «Camara» que comparten las pasadas. El radio que se ve de un nodo es su radio por el
//! factor: los topes de zoom los pone quien integra.

use super::puente::{CamaraGpu, Escena};

/// Ver el puente.
pub fn camara_de(escena: &Escena, ancho: u32, alto: u32) -> CamaraGpu {
    let sx = 2.0 * escena.escala / ancho as f32;
    let sy = 2.0 * escena.escala / alto as f32;
    CamaraGpu {
        transform: [sx, sy, -escena.centro_x * sx, -escena.centro_y * sy],
        caja: [0.0; 4],
        // los nodos no se vuelven a subir por el zoom: el factor va aquí
        extra: [escena.resaltado as f32, escena.factor_radio, 0.0, 0.0],
    }
}

/// Los bordes de lo que se ve, en mundo (x0, y0, x1, y1): la vista de ancho × alto centrada en la
/// escena. Solo con tamaño y escala: si no, `None`.
pub fn vista(escena: &Escena) -> Option<[f32; 4]> {
    if escena.ancho == 0 || escena.alto == 0 || escena.escala <= 0.0 {
        return None;
    }
    let (medio_x, medio_y) = (
        escena.ancho as f32 * 0.5 / escena.escala,
        escena.alto as f32 * 0.5 / escena.escala,
    );
    Some([
        escena.centro_x - medio_x,
        escena.centro_y - medio_y,
        escena.centro_x + medio_x,
        escena.centro_y + medio_y,
    ])
}

/// El hueco de la escena, en mundo (x0, y0, x1, y1), si lo hay: con área, finito y con vista (un
/// hueco es un trozo de la vista: sin vista, no cuenta).
pub fn hueco(escena: &Escena) -> Option<[f32; 4]> {
    vista(escena)?;
    let h = escena.hueco;
    (h.iter().all(|x| x.is_finite()) && h[2] > h[0] && h[3] > h[1]).then_some(h)
}

/// Lo que limita dónde puede estar algo: la vista y su hueco, si los hay.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bordes {
    pub(super) vista: Option<[f32; 4]>,
    pub(super) hueco: Option<[f32; 4]>,
}

impl Bordes {
    pub(super) fn de(escena: &Escena) -> Self {
        Bordes {
            vista: vista(escena),
            hueco: hueco(escena),
        }
    }
}

/// Lo que se mete en un hueco menos que esto (mundo) no cuenta: los redondeos de llevar algo justo
/// a su borde.
pub(super) const HOLGURA_HUECO: f32 = 1e-4;

/// Si la caja `c` entra en el hueco `h`, más que los redondeos.
pub(super) fn entra(c: [f32; 4], h: [f32; 4]) -> bool {
    c[0] < h[2] - HOLGURA_HUECO
        && c[2] > h[0] + HOLGURA_HUECO
        && c[1] < h[3] - HOLGURA_HUECO
        && c[3] > h[1] + HOLGURA_HUECO
}

/// Lo que hay que mover (x, y) las cajas `cajas` (mundo, las de las burbujas o las celdas de una
/// pieza, que se mueven juntas), dentro de la vista `v`, para que ninguna entre en el hueco `h`: por
/// el lado de él que las saca con menos camino sin sacarlas de la vista. Cada caja cuenta por sí
/// misma: una pieza en L alrededor de una esquina del hueco no entra en él, y una grande sale con lo
/// justo para la burbuja que entra. Si el camino más corto lleva a un sitio `ocupado`, el siguiente
/// que no lo esté (si todos lo están, el más corto). Si ninguna entra, o ningún lado las deja en la
/// vista, nada.
pub(super) fn fuera_del_hueco(
    cajas: &[[f32; 4]],
    v: [f32; 4],
    h: [f32; 4],
    ocupado: impl Fn([f32; 2]) -> bool,
) -> [f32; 2] {
    if !cajas.iter().any(|&c| entra(c, h)) {
        return [0.0, 0.0];
    }
    let e = HOLGURA_HUECO;
    let en_x = |c: &[f32; 4]| c[0] < h[2] - e && c[2] > h[0] + e;
    let en_y = |c: &[f32; 4]| c[1] < h[3] - e && c[3] > h[1] + e;
    let hasta = |f: &dyn Fn(&[f32; 4]) -> Option<f32>| cajas.iter().filter_map(f).fold(0.0_f32, f32::max);
    // lo que tiene que andar hacia cada lado lo que, en esa dirección, choca con el hueco
    let izquierda = hasta(&|c| (en_y(c) && c[0] < h[2] - e).then(|| c[2] - h[0]));
    let derecha = hasta(&|c| (en_y(c) && c[2] > h[0] + e).then(|| h[2] - c[0]));
    let arriba = hasta(&|c| (en_x(c) && c[1] < h[3] - e).then(|| c[3] - h[1]));
    let abajo = hasta(&|c| (en_x(c) && c[3] > h[1] + e).then(|| h[3] - c[1]));
    let todo = cajas.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, c| {
        [a[0].min(c[0]), a[1].min(c[1]), a[2].max(c[2]), a[3].max(c[3])]
    });
    let vale = |m: [f32; 2]| {
        todo[0] + m[0] >= v[0] - e
            && todo[2] + m[0] <= v[2] + e
            && todo[1] + m[1] >= v[1] - e
            && todo[3] + m[1] <= v[3] + e
            && !cajas
                .iter()
                .any(|c| entra([c[0] + m[0], c[1] + m[1], c[2] + m[0], c[3] + m[1]], h))
    };
    let mut lados: Vec<[f32; 2]> = [[-izquierda, 0.0], [derecha, 0.0], [0.0, -arriba], [0.0, abajo]]
        .into_iter()
        .filter(|&m| m != [0.0, 0.0] && vale(m))
        .collect();
    lados.sort_by(|a, b| (a[0].abs() + a[1].abs()).total_cmp(&(b[0].abs() + b[1].abs())));
    lados
        .iter()
        .find(|&&m| !ocupado(m))
        .or(lados.first())
        .copied()
        .unwrap_or([0.0, 0.0])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cerca(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-4
    }

    fn escena() -> Escena {
        Escena {
            centro_x: 10.0,
            centro_y: -5.0,
            escala: 2.0,
            resaltado: 3,
            factor_radio: 1.0,
            ..Escena::default()
        }
    }

    #[test]
    fn lleva_el_centro_al_centro_de_la_textura() {
        let c = camara_de(&escena(), 1000, 500);
        assert!(cerca(10.0 * c.transform[0] + c.transform[2], 0.0));
        assert!(cerca(-5.0 * c.transform[1] + c.transform[3], 0.0));
        assert!(cerca(c.transform[0], 2.0 * 2.0 / 1000.0));
        assert!(cerca(c.transform[1], 2.0 * 2.0 / 500.0));
        assert!(
            cerca(c.extra[0], 3.0) && cerca(c.extra[2], 0.0),
            "resaltado, y nada de vórtice"
        );
    }

    #[test]
    fn lleva_el_factor_de_radio() {
        let e = Escena {
            factor_radio: 0.5,
            ..escena()
        };
        let z = camara_de(&e, 1000, 500);
        assert!(cerca(z.extra[1], 0.5) && cerca(z.extra[2], 0.0));
    }
}
