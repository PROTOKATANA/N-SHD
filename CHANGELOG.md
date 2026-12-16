# Cambios

## Sin publicar

- El agujero negro y los nodos (líquido, vórtice y fluido), sacados de CORTEX a una biblioteca sin
  interfaz: la lógica en Rust, la GPU en C++ y `cxx` entre ambos.
- El visor: la galería en una ventana Vulkan, sin Flutter.
- `PasadaGota`: el vórtice como un líquido suelto, sin pared, que choca con otros nodos y con los bordes de la
  vista y va siempre con su enlace. Va en piezas (partículas, campo, canales y pintura) y se repite bit a bit. El visor
  deja arrastrar los nodos, tiene guiones para probar los choques sin ratón y vuelca fotogramas de los nodos.
- El banco del visor: `SHD_BANCO_GPU` y `SHD_NODOS_MALLA`; `Pasada` y `Fluido` dicen qué miden por dentro.
- El líquido de los enlaces, con las celdas de su rejilla tan pequeñas como quepan: la misma imagen, de 0,18 a 0,09 ms con 9 nodos y de 4,6 a 0,54 ms con una malla de 16 × 16.
- El Jacobi del vórtice, en bloques de 16 × 16 con 5 iteraciones por lanzamiento (`nucleo/comun/bloque_hlsl.h`): el mismo resultado bit a bit, de 0,062 a 0,042 ms.
- El informe de RAYO y LEGO sobre los nodos, con cada medida: `nucleo/nodos/RAYO-LEGO.md`.
- La gota sin trozos sueltos (`SueltosGota`): solo se pinta el líquido unido a su cuerpo, por la gota o por los canales.
  Lo suelto sigue en la simulación y se ve otra vez al volver. En los cuatro guiones del visor, de 10 fotogramas con
  trozos a ninguno (el contador aún marca 3, el borde suavizado del líquido sobre el canto de un nodo); la gota sin
  trozos, idéntica byte a byte. Cuesta 0,18 ms en la GPU a 1280 × 800 (la escena de la gota, de 0,76 a 0,94).
- `Pasada :: preparar` no avanza nada que dependa del tiempo: la gota y el vórtice avanzan al subir. Un integrador que
  prepara y abandona el fotograma (sin imagen libre) les quitaba tiempo: en CORTEX, con los nodos moviéndose, la gota
  simulaba 41-90 subpasos por segundo de 120. La misma imagen en el visor.
- La gota envuelta (sin vórtice libre): el líquido de los enlaces le pinta un anillo
  que sigue su forma, leyendo de la gota lo lejos que queda (`DistanciaGota`, la distancia de sus canales); sus canales
  son solo sus enlaces, un 70 % más cortos, y choca con la vista a lo que asoma el anillo. Más barata que la libre
  (simular 0,754 ms frente a 0,83; pintar 0,097 frente a 0,13); el líquido, de 0,133 a 0,139. En el visor, con
  `SHD_GOTA_ENVUELTA`. Ver RAYO-LEGO.md.
- Quitado el vórtice rígido (`PasadaVortice`, su fluido `Fluido` y `fluido_stam`), una versión de prueba: el vórtice de
  los nodos es la gota. El visor deja una sola escena de nodos, `nodos` (tecla `2`); `gota` y la tecla `3` ya no existen.
- Quitada la gota libre (`Escena :: vortice_libre`), una versión de prueba: la gota va siempre envuelta, sus canales son
  solo sus enlaces y `PasadaLiquido` exige la gota (`PasadaLiquido(const DistanciaGota & , bool con_rejilla)`). El
  visor la abre así sin variables; `SHD_GOTA_ENVUELTA` ya no existe. Fuera también lo que solo usaba la libre: las gotas
  ajenas y la fusión gradual con los tubos ajenos en el cbuffer de la gota, y lo que se hundía la gota del vórtice en el
  líquido de los enlaces. La imagen, idéntica byte a byte.
- `PasadaLiquido` pinta los enlaces de un grafo sin vórtice: esperaba la distancia de la gota, que sin vórtice no se
  crea nunca, y el grafo salía vacío. Ahora ata una vacía en su lugar; con vórtice, la imagen no cambia.
- Los nodos no se tocan (`separar_nodos`, `shd::nodos::choque`): el choque del antiguo motor de fuerzas de CORTEX, a
  1,5 veces la suma de sus radios. El arrastrado no cede, salvo contra un nodo que el borde acaba de devolver, y un
  choque no saca a un nodo de la vista. El vórtice no choca: los nodos siguen atravesando la gota. El visor lo aplica
  en cada fotograma, y la pared de su guion `pared` queda tan junta como deja el choque.
- La física de las pestañas de CORTEX (`shd::nodos::fisica`), copiada tal cual de su rama de las pestañas: el layout
  de d3 con Barnes-Hut y cúmulos por grupo, `fuerzas_para`, la colocación asentada de un tirón y las órdenes del ratón
  (llevar clavado, soltar, liberar). Sin rayon, con el mismo resultado bit a bit; el hilo y la disposición guardada se
  quedan en la aplicación. `FisicaGrafo` la da a C++, y el visor la enseña en la escena `pestanas` (tecla `3`), con las
  40 pestañas de la demostración de CORTEX.
- La unión de los racimos de la colmena, más barata sin cambiar un bit (`UnionRacimos`): rechazo por envolvente antes
  de comprobar celda a celda, descarte de sitios de encaje sin filtrar y las ranuras de cada pareja de piezas guardadas
  entre fotogramas (hasta 16 MiB). Con 128 racimos y uno arrastrado, de 241 a 26 ms por fotograma de media (p50 de 256
  a 8 ms); con 6, de 133 a 59 µs. Lo vigila un golden bit a bit de la colmena (`golden.rs`: posiciones, piezas y los
  cbuffers del líquido, la cámara y los racimos) y `examples/banco_colmena.rs` lo mide. Las imágenes del visor,
  idénticas byte a byte.
- El líquido de la colmena, más barato en la GPU con la misma imagen byte a byte: en el *pixel shader*, los nodos y
  los enlaces de cada celda de la rejilla en dos bucles, la distancia a la gota de un nodo reutilizada entre las piezas
  del píxel, sin la distancia aparte de los tubos y con ramas que la *wave* toma igual; en el anfitrión, solo se sube la
  parte usada de `LiquidoGpu` y `RacimosGpu`, y «Racimos» como variable MUTABLE sin búferes dinámicos. Con 128 racimos a
  1920 × 1080 en una GTX 1070, el fotograma de GPU de 4,63 a 3,65 ms (p50); con 6 y 12 racimos, un 12 % menos; grabarlo
  en la CPU, de un 15 a un 37 % menos. Las suposiciones sobre cómo rellena Rust el cbuffer, con `static_assert` y
  comentadas. Volcados del visor de ocho escenas, idénticos.
- La colmena, otra vez más barata en la CPU sin cambiar un bit: rechazo por envolvente de cada pareja de celdas en un
  solo sitio (`RechazoPar`, junto a `dentro`), usado por la unión y el choque; en la unión, los racimos ajenos una vez
  por pareja y los encajes del arrastrado desde la caché de ranuras; en el choque, sin reservar los pares de celdas
  antes de saber si hacen falta; en la red de canales, una prueba barata de «dentro de la burbuja» antes de medir la
  distancia. Con 128 racimos: el p99 de la unión con piezas grandes que se atraen, de 2,2 a 1,0 ms; el choque
  arrastrando contra otros, de 5,7 a 2,7 ms (p50); el líquido, un 26 % menos. El golden de la colmena pasa a 16
  escenarios. Las imágenes del visor, idénticas byte a byte.
- La unión de la colmena sin el tirón del arranque y sin trabajo en reposo, sin cambiar un bit: en `ranuras`, rejillas
  de los pares (solo si la caja es razonable para los pares que hay) y cada sitio probado una vez; los racimos ajenos,
  acotados antes de probarlos. Y si la entrada de `unir` es la misma, bit a bit, que la de una llamada que no movió nada
  ni cambió el estado, devuelve lo mismo sin recalcular (el `dt` no cuenta: solo escala lo que ya se mueve). Con 128
  racimos: el fotograma más lento del arranque, de 66–83 a 15 ms (p99 de 55 a 14 ms); quietos, de 7 ms a 0,1 µs por
  fotograma, también con el `dt` de un reloj. El golden de la colmena pasa a 18 escenarios, con el arranque y el
  reposo interrumpido por cada entrada. Las imágenes del visor, idénticas byte a byte.
- Quitados los nodos (`shd::nodos`, `nucleo/nodos`): la gota, el líquido de los enlaces, su choque y la física de las
  pestañas, con lo que solo usaban ellos (`nucleo/comun/bloque_hlsl.h` y `CopiaCpu`). El visor deja dos escenas,
  `agujero` (tecla `1`) y `colmena` (tecla `2`); `nodos` y `pestanas` ya no existen. Las variables del visor pierden
  el `NODOS`: `SHD_VOLCAR` y `SHD_GUION`, y los volcados de la colmena se llaman `fotograma-<n>.ppm`.
  `SHD_NODOS_FPS` y `SHD_NODOS_MALLA` ya no existen. El agujero y la colmena, idénticos byte a byte.
- La colmena con una muesca en la vista (`Escena::hueco`, en mundo: la de una ventana, donde va otra cosa). Es un
  borde más para los racimos: ninguna burbuja entra en ella, contada cada una por sí misma (una pieza en L alrededor
  de su esquina no se mueve; una grande sale lo justo). Lo que queda dentro, también si la muesca crece hasta lo que
  tenía al lado, sale poco a poco por su lado más corto, empujando lo que puede apartarse; si allí hay algo que no
  puede (un racimo en un pasillo contra el borde), por el siguiente. Un choque no lo saca de golpe a través de su
  vecino. El arrastrado se desliza por su borde, sin entrar con sus celdas. Ningún canal la cruza: cada enlace va por
  su camino de siempre si no la cruza; si la cruza, por otras piezas sin cruzarla, o si no, rodeándola por su
  esquina, a un tubo y su separación de ella, con un punto de paso del grosor del tubo. Cuando la muesca no estorba,
  los canales son los de siempre. Los nodos sin celdas no chocan, tampoco con ella. La muesca va en una esquina de la
  vista. Límites conocidos, raros: en colmenas muy densas (de 15 racimos arriba) lo que sale puede ir y venir entre
  dos lados, o quedarse dentro si ningún lado recto lo deja salir; y con el cbuffer del líquido lleno, un canal que
  tendría que rodearla va recto. En el visor, `SHD_MUESCA=<a>x<b>`. Sin muesca, todo idéntico: el golden y las
  imágenes, byte a byte.
