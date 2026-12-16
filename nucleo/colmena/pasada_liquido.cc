# include "pasada_liquido.h"

# include <algorithm>

# include <cstddef>

# include <cstdint>

# include <cstring>

# include <string>

# include <utility>


# include "PipelineState.h"

# include "RefCntAutoPtr.hpp"

# include "Shader.h"

# include "ShaderResourceBinding.h"

# include "computo.h"

# include "gpu.h"

# include "pipeline_comun.h"

using namespace Diligent ;

namespace shd :: colmena {

namespace {

constexpr const char * liquido_vs = R"(
cbuffer Camara { float4 transform; float4 caja; float4 extra; };
struct Salida { float4 Position : SV_POSITION; float2 Mundo : TEXCOORD0; };
void main(in uint vid : SV_VertexID, out Salida o) {
  float2 esquinas[6] = { float2(0,0), float2(1,0), float2(1,1),
                         float2(0,0), float2(1,1), float2(0,1) };
  float2 w = lerp(caja.xy, caja.zw, esquinas[vid]);
  float2 ndc = w * transform.xy + transform.zw;
  // Vulkan y GLES recorren la imagen importada desde bordes verticales opuestos.
  o.Position = float4(ndc.x, -ndc.y, 0.0, 1.0);
  o.Mundo = w;
})" ;

constexpr const char * liquido_ps = R"(
cbuffer Camara { float4 transform; float4 caja; float4 extra; };
cbuffer Liquido {
  float4 forma;           // gota, cuello, fusión, opacidad
  float4 cuenta;          // oscurecer, nodos, enlaces, filas de la rejilla
  float4 rejilla;         // x0, y0, lado de celda (mundo), columnas
  float4 nodos[256];      // x, y, radio que se ve (mundo), radio del enlace (mundo)
  float4 colores[256];    // rgb, y en a el radio (mundo) de su racimo, envuelto en su burbuja; 0, sin racimo
  uint4 aristas[256];     // dos enlaces por elemento: (a0, b0, a1, b1)
  uint4 celdas[256];      // por celda: inicio (16 bits bajos) y cuántos (16 altos)
  uint4 indices[3068];    // dos elementos de 16 bits por uint: nodo i, o enlace nodos + e
  float4 anillo;          // lo que asoma el anillo alrededor de cada gota (radios), 0, 0, 0
};
// el de la pasada de los racimos (RacimosGpu) : sus celdas
cbuffer Racimos {
  float4 r_forma;         // alto de una celda, su ancho, el radio de sus esquinas, la apotema pegada
  float4 r_cuenta;        // celdas, racimos, 0, 0
  float4 r_colores[128];
  uint4 r_racimos[128];   // la primera celda de cada racimo y cuántas
  float4 r_celdas[512];   // cada celda : su centro (x, y, mundo), su racimo, 0
};
struct Entrada { float4 Position : SV_POSITION; float2 Mundo : TEXCOORD0; };

// Unión suave polinómica; h es el peso de a (sirve también para el color).
// Se escribe como min(a, b) menos el redondeo, no como lerp(b, a, h) - ...:
// con b = 1e9 (el campo vacío) el lerp resta números grandes y en float32
// redondea la distancia a múltiplos de 64 (un disco de borde duro).
// Unión suave cúbica : la del cuello. La cuadrática (smin) es continua en la pendiente pero no en la
// curvatura : donde un tubo sale rasante de su burbuja, casi paralelo a ella, el cuello se fundía en
// una franja que acababa en esquina viva; con la cúbica, en curva (Katana, 2026-12-05). Abulta k / 6,
// no k / 4 : con el mismo k, los cuellos salen algo más finos (con más k, la franja volvía)
float smin3(float a, float b, float k, out float h) {
  h = saturate(0.5 + 0.5 * (b - a) / k);
  float m = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - m * m * m * k / 6.0;
}

float smin(float a, float b, float k, out float h) {
  h = saturate(0.5 + 0.5 * (b - a) / k);
  float m = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - m * m * k * 0.25;
}

// La distancia exacta a un hexágono con la punta arriba, de la apotema dada, centrado en el origen,
// negativa dentro (la de la pasada de los racimos, sin redondear las esquinas)
float hexagono_punta(float2 p , float apotema , float lado) {

	const float2 k = float2(-0.866025404 , 0.5) ;

	p = abs(p.yx) ;

	p -= 2.0 * min(dot(k , p) , 0.0) * k ;

	p -= float2(clamp(p.x , -lado , lado) , apotema) ;

	return length(p) * sign(p.y) ;

}

// Unión suave cúbica sin factor de mezcla : la de las celdas de un racimo
float smin3_d(float a , float b , float k) {

	float m = max(k - abs(a - b) , 0.0) / k ;

	return min(a , b) - m * m * m * k / 6.0 ;

}

// La burbuja de un nodo, negativa dentro. La de un racimo (colores.a, su radio) son sus celdas
// pegadas a sus vecinas, crecidas lo que asoma su anillo (Katana,
// 2026-12-06) : su distancia exacta, sin rejillas, sin partículas y sin bultos. Las celdas se unen
// con la smin cúbica, de una apotema : rellena las muescas entre las puntas de las del borde, y la
// burbuja va en curva de una a otra, sin esquinas. Solo abulta en esas muescas, y menos que la
// holgura de la burbuja (HOLGURA_BURBUJA, en la red). Una celda que queda más lejos que la más cercana
// más la fusión no cambia nada : se salta
float gota_nodo(float2 p , uint e) {

	float r = colores[e].a ;

	[branch] if (r > 0.0) {

		uint4 rac = r_racimos[e] ;

		if (rac.y == 0u) { return 1e9 - anillo.x * r ; }

		float apotema = r_forma.w ;

		float lado = 0.577350269 * apotema ;

		// Lo más lejos que llega un vértice de una celda desde su centro: su punta.
		float punta = apotema * 1.1547005 ;

		float margen = apotema + punta ;

		uint fin = rac.x + rac.y ;

		// La primera celda frente a 1e9 nunca se descarta ni mezcla en smin3.
		float d = hexagono_punta(p - r_celdas[rac.x].xy , apotema , lado) ;

		for (uint c = rac.x + 1u ; c < fin ; ++c) {

			float2 q = p - r_celdas[c].xy ;

			// Prueba equivalente a length(q) - punta > d + apotema elevada al cuadrado.
			// Por distinto redondeo no decide igual bit a bit en el límite, pero allí la celda
			// descartada aporta a lo sumo ~1e-15 en smin3_d, absorbido al restarlo de d : no cambia el resultado.
			float lim = d + margen ;

			if (lim < 0.0 || dot(q , q) > lim * lim) { continue ; }

			d = smin3_d(hexagono_punta(q , apotema , lado) , d , apotema) ;

		}

		return d - anillo.x * r ;

	}

	// el ancla de un puente, en medio de varios racimos de una pieza : no es una gota, su cuello se
	// funde con la burbuja de su pieza
	if (r < 0.0) { return 1e9 ; }

	return length(p - nodos[e].xy) - forma.x * nodos[e].z ;

}

// Lee el k-ésimo índice de 16 bits empaquetado en `indices` (ocho por uint4)
uint elemento(uint k) {

	uint doble = indices[k >> 3][(k >> 1) & 3u] ;

	return (k & 1u) != 0u ? (doble >> 16) : (doble & 0xFFFFu) ;

}

// Las piezas distintas que un píxel guarda en registros para fundir sus gotas.
// Solo vale para PIEZAS = 4 : los selectores en0..en3 y las ramas de abajo lo asumen (cambiarla compila y rompe).
static const uint PIEZAS = 4u;

float4 main(in Entrada i) : SV_TARGET {
  float2 p = i.Mundo;
  // Las gotas de piezas distintas no se funden entre sí : dos racimos cercanos siguen siendo dos
  // gotas, no una masa (Katana, 2026-11-07). Las de una misma pieza, sí : los racimos unidos son una
  // sola burbuja (Katana, 2026-11-24). Cada pieza del píxel lleva su campo, y el cuello de un enlace
  // se funde con la burbuja de la pieza de cada extremo, así que un enlace que sale de una pieza por
  // otro racimo que el suyo también tiene cuello. Al final gana el más cercano. Y los tubos de los
  // enlaces se unen entre sí, sin las gotas, en un campo aparte : donde se solapan son un solo canal
  // del mismo ancho, y donde se separan, una Y limpia. Con la fusión del cuello (antes, 487781a) dos
  // tubos cercanos tendían una membrana a medias, con agujeros, y dos que se solapaban daban un canal
  // más ancho (Katana, 2026-11-26). Qué tubos hay lo decide la red (motor/src/colmena/liquido/red.rs)
	float dn = 1e9 ;

	float3 coln = float3(0.0 , 0.0 , 0.0) ;

	float dt = 1e9 ;

	float3 colt = float3(0.0 , 0.0 , 0.0) ;

	float h ;
  // las piezas del píxel : su número, su burbuja y su color. Las que no quepan, sueltas en dn
  float pieza_d[PIEZAS] = { 1e9, 1e9, 1e9, 1e9 };
  float3 pieza_c[PIEZAS] = { float3(0.0, 0.0, 0.0), float3(0.0, 0.0, 0.0), float3(0.0, 0.0, 0.0), float3(0.0, 0.0, 0.0) };
	// Centinela de hueco libre : las piezas son números de racimo, 15 000 000 + punto de paso o
	// 16 000 000 + junta (motor/src/colmena/liquido/red.rs, PIEZA_PASO y PIEZA_JUNTA), muy por debajo de 2^32, así que uint(nodos[e].w)
	// nunca satura ni coincide con 0xFFFFFFFFu.
	uint pieza_n[PIEZAS] = { 0xFFFFFFFFu , 0xFFFFFFFFu , 0xFFFFFFFFu , 0xFFFFFFFFu } ;
  uint piezas = 0u;
  uint nn = (uint)cuenta.y;
  // Solo los elementos de la celda del píxel (los demás están más lejos que
  // su radio más la fusión: no cambian la smin), en el orden de siempre:
  // nodos y luego enlaces
  uint cols = (uint)rejilla.w;
  uint filas = (uint)cuenta.w;
  int2 c = clamp(int2(floor((p - rejilla.xy) / rejilla.z)), int2(0, 0), int2(cols - 1u, filas - 1u));
  uint celda = (uint)c.y * cols + (uint)c.x;
  uint w = celdas[celda >> 2][celda & 3u];
  uint inicio = w & 0xFFFFu;
  uint fin = inicio + (w >> 16);

	// Caché de una ranura del último nodo cuya gota se evaluó fuera de `pieza_*` (precalentada al
	// desbordar el bucle de nodos y reutilizada en los enlaces) : vale porque gota_nodo solo depende
	// de p y del índice del nodo, y se deja en una ranura porque dos suben la presión de registros.
	uint ult_x = 0xFFFFFFFFu ;

	float ult_g = 1e9 ;

	uint k = inicio ;

	// Invariante : en cada lista de celda van primero todos los nodos (0..nn-1) y luego los enlaces
	// (nn..), garantizado por motor/src/colmena/liquido/rejilla.rs:226-231 y 290-298.
	for ( ; k < fin ; ++k) {

		uint e = elemento(k) ;

		if (e >= nn) { break ; }

		// la gota, en el campo de su pieza, fundida con las demás de la pieza como en nodos : la
		// fusión, en radios de la gota que llega
		float g = gota_nodo(p , e) ;

		uint n = uint(nodos[e].w) ;

		// Cadenas explícitas (sin índice dinámico) para que pieza_* no salga de registros a memoria local;
		// además las condiciones sobre pieza_n y piezas son uniformes dentro de cada celda de la rejilla.
		bool en0 = pieza_n[0] == n ;

		bool en1 = pieza_n[1] == n ;

		bool en2 = pieza_n[2] == n ;

		bool en3 = pieza_n[3] == n ;

		[branch] if (en0 || en1 || en2 || en3) {

			float pd = en0 ? pieza_d[0] : (en1 ? pieza_d[1] : (en2 ? pieza_d[2] : pieza_d[3])) ;

			float3 pc = en0 ? pieza_c[0] : (en1 ? pieza_c[1] : (en2 ? pieza_c[2] : pieza_c[3])) ;

			pd = smin(g , pd , forma.z * nodos[e].z , h) ;

			pc = lerp(pc , colores[e].rgb , h) ;

			if (en0) {

				pieza_d[0] = pd ;

				pieza_c[0] = pc ;

			} else if (en1) {

				pieza_d[1] = pd ;

				pieza_c[1] = pc ;

			} else if (en2) {

				pieza_d[2] = pd ;

				pieza_c[2] = pc ;

			} else {

				pieza_d[3] = pd ;

				pieza_c[3] = pc ;

			}

		} else [branch] if (piezas < PIEZAS) {

			if (piezas == 0u) {

				pieza_n[0] = n ;

				pieza_d[0] = g ;

				pieza_c[0] = colores[e].rgb ;

			} else if (piezas == 1u) {

				pieza_n[1] = n ;

				pieza_d[1] = g ;

				pieza_c[1] = colores[e].rgb ;

			} else if (piezas == 2u) {

				pieza_n[2] = n ;

				pieza_d[2] = g ;

				pieza_c[2] = colores[e].rgb ;

			} else {

				pieza_n[3] = n ;

				pieza_d[3] = g ;

				pieza_c[3] = colores[e].rgb ;

			}

			++piezas ;

		} else {

			if (g < dn) {

				dn = g ;

				coln = colores[e].rgb ;

			}

			ult_x = e ;

			ult_g = g ;

		}

	}

	// Las posiciones libres conservan 1e9, el valor inicial de dn.
	[unroll] for (uint j = 0u ; j < PIEZAS ; ++j) {

		if (pieza_d[j] < dn) {

			dn = pieza_d[j] ;

			coln = pieza_c[j] ;

		}

	}

	for ( ; k < fin ; ++k) {

		uint q = elemento(k) - uint(cuenta.y) ;

		uint4 par = aristas[q >> 1] ;

		uint a = (q & 1u) != 0u ? par.z : par.x ;

		uint b = (q & 1u) != 0u ? par.w : par.y ;

		float2 pa = nodos[a].xy ;

		float2 ab = nodos[b].xy - pa ;

		float t = saturate(dot(p - pa , ab) / max(dot(ab , ab) , 1e-6)) ;

		// el tubo del enlace, del grosor de los de nodos, con su color, el del tramo; unido a los
		// demás tubos con un redondeo de su radio : engorda a lo sumo un cuarto de él donde se tocan
		float tubo = length(p - pa - ab * t) - forma.y * anillo.y ;

		float3 colc = lerp(colores[a].rgb , colores[b].rgb , t) ;

		dt = smin(tubo , dt , forma.y * anillo.y , h) ;

		colt = lerp(colt , colc , h) ;

		// y el cuello, el tubo fundido con la burbuja de la pieza de cada extremo (una vez si los
		// dos son de la misma), tan grande como la gota del extremo, como en nodos; al fundirse, su
		// color pasa al de la burbuja
		float c = tubo ;

		uint x = a ;

		uint otro = uint(nodos[a].w) == uint(nodos[b].w) ? 0xFFFFFFFFu : b ;

		[loop] while (x != 0xFFFFFFFFu) {

			uint n = uint(nodos[x].w) ;

			bool en0 = pieza_n[0] == n ;

			bool en1 = pieza_n[1] == n ;

			bool en2 = pieza_n[2] == n ;

			bool en3 = pieza_n[3] == n ;

			// si su pieza no está en la celda, la gota sola : leer su distancia cuesta, solo entonces
			[branch] if (en0 || en1 || en2 || en3) {

				float g = en0 ? pieza_d[0] : (en1 ? pieza_d[1] : (en2 ? pieza_d[2] : pieza_d[3])) ;

				float3 gc = en0 ? pieza_c[0] : (en1 ? pieza_c[1] : (en2 ? pieza_c[2] : pieza_c[3])) ;

				c = smin3(g , c , forma.z * nodos[x].z , h) ;

				colc = lerp(colc , gc , h) ;

			} else {

				float g ;

				[branch] if (x == ult_x) {

					g = ult_g ;

				} else {

					g = gota_nodo(p , x) ;

					ult_x = x ;

					ult_g = g ;

				}

				c = smin3(g , c , forma.z * nodos[x].z , h) ;

				colc = lerp(colc , colores[x].rgb , h) ;

			}

			x = otro ;

			otro = 0xFFFFFFFFu ;

		}

		if (c < dn) {

			dn = c ;

			coln = colc ;

		}

	}

	float d = min(dn , dt) ;

	float3 col = dn <= dt ? coln : colt ;
  // un píxel de suavizado en el borde. La distancia se recorta a 4 píxeles
  // antes de derivarla: entre una celda vacía (d = 1e9) y otra con
  // elementos, fwidth(d) se dispararía y dejaría la cobertura al 50% (una
  // raya en el borde de la celda). Donde el líquido se ve, d y sus vecinos
  // están por debajo de ~3 píxeles: el recorte no cambia nada
  float pixel = max(fwidth(p.x), fwidth(p.y));
  float dc = min(d, 4.0 * pixel);
  float cobertura = saturate(0.5 - dc / max(fwidth(dc), 1e-6));
  return float4(col * (1.0 - cuenta.x), forma.w * cobertura);
})" ;

}  // namespace

// Pipeline y cbuffer del líquido, en un dispositivo

struct PasadaLiquido :: Pipelines {

	IRenderDevice * device = nullptr ;

	RefCntAutoPtr<IPipelineState> pipeline ;

	RefCntAutoPtr<IShaderResourceBinding> binding ;

	RefCntAutoPtr<IBuffer> uniforme ;

	bool crear(const Gpu & gpu , IBuffer * camara , std :: string & error) {

		device = gpu.device ;

		ShaderCreateInfo shader ;

		shader.SourceLanguage = SHADER_SOURCE_LANGUAGE_HLSL ;

		shader.Desc.UseCombinedTextureSamplers = true ;

		shader.EntryPoint = "main" ;

		RefCntAutoPtr<IShader> vs , ps ;

		shader.Desc.Name = "Colmena liquido VS" ;

		shader.Desc.ShaderType = SHADER_TYPE_VERTEX ;

		shader.Source = liquido_vs ;

		gpu.device->CreateShader(shader , &vs) ;

		shader.Desc.Name = "Colmena liquido PS" ;

		shader.Desc.ShaderType = SHADER_TYPE_PIXEL ;

		shader.Source = liquido_ps ;

		gpu.device->CreateShader(shader , &ps) ;

		if (!vs || !ps) { return gpu_fallo(error , "No se pudieron compilar los shaders del liquido") ; }

		BufferDesc desc ;

		desc.Name = "Colmena liquido uniforms" ;

		desc.Size = sizeof(LiquidoGpu) ;

		desc.Usage = USAGE_DEFAULT ;

		desc.BindFlags = BIND_UNIFORM_BUFFER ;

		desc.ImmediateContextMask = gpu.mascara ;

		gpu.device->CreateBuffer(desc , nullptr , &uniforme) ;

		if (!uniforme) { return gpu_fallo(error , "No se pudo crear el uniform del liquido") ; }

		GraphicsPipelineStateCreateInfo pso = gpu_pso_mezcla("Colmena liquido") ;

		// El cbuffer de los racimos se enlaza al SRB después de preparar las dos pasadas.

		const ShaderResourceVariableDesc fijas[] = {

			{ SHADER_TYPE_VERTEX | SHADER_TYPE_PIXEL , "Camara" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC } ,

			{ SHADER_TYPE_PIXEL , "Liquido" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC , SHADER_VARIABLE_FLAG_NO_DYNAMIC_BUFFERS } ,

			{ SHADER_TYPE_PIXEL , "Racimos" , SHADER_RESOURCE_VARIABLE_TYPE_MUTABLE , SHADER_VARIABLE_FLAG_NO_DYNAMIC_BUFFERS }

		} ;

		pso.PSODesc.ResourceLayout.DefaultVariableType = SHADER_RESOURCE_VARIABLE_TYPE_MUTABLE ;

		pso.PSODesc.ResourceLayout.Variables = fijas ;

		pso.PSODesc.ResourceLayout.NumVariables = 3 ;

		pso.pVS = vs ;

		pso.pPS = ps ;

		pso.PSODesc.ImmediateContextMask = gpu.mascara ;

		gpu.device->CreateGraphicsPipelineState(pso , &pipeline) ;

		if (!pipeline) { return gpu_fallo(error , "No se pudo crear el pipeline del liquido") ; }

		gpu_fijar_variable(pipeline , "Camara" , camara) ;

		gpu_fijar_variable(pipeline , "Liquido" , uniforme) ;

		pipeline->CreateShaderResourceBinding(&binding , true) ;

		return true ;

	}

} ;

PasadaLiquido :: PasadaLiquido(const PasadaRacimos & racimos , bool con_rejilla) : racimos_(racimos) , con_rejilla_(con_rejilla) {}

PasadaLiquido :: ~PasadaLiquido() = default ;

bool PasadaLiquido :: preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & camara , std :: string & error) {

	if (!pipes_ || pipes_->device != gpu.device) {

		auto nuevos = std :: make_unique<Pipelines>() ;

		if (!nuevos->crear(gpu , f.uniforme_camara , error)) { return false ; }

		pipes_ = std :: move(nuevos) ;

		atado_ = nullptr ;

		anillo_subido_ = false ;

	}

	const rust :: Slice<const Nodo> nodos(f.nodos->data() , f.nodos->size()) ;

	const rust :: Slice<const std :: uint32_t> aristas(f.aristas->data() , f.aristas->size()) ;

	const rust :: Slice<const std :: uint32_t> piezas = f.piezas ? rust :: Slice<const std :: uint32_t>(f.piezas->data() , f.piezas->size()) : rust :: Slice<const std :: uint32_t>() ;

	hay_ = f.escena.cuenta_nodos && rellenar_liquido(f.escena , nodos , aristas , piezas , liquido_ , camara , con_rejilla_) ;

	return true ;

}

void PasadaLiquido :: subir(IDeviceContext * ctx , const Fotograma &) {

	if (!hay_) { return ; }

	// Invariantes de motor/ de las que dependen la subida parcial y el bucle partido del shader :
	// 1. Listas empaquetadas por orden de celda (inicio + cuántos de la última celda = total usado) :
	//    motor/src/colmena/liquido/rejilla.rs:267-278.
	// 2. `anillo` es el único campo tras `indices` en LiquidoGpu : motor/src/colmena/puente.rs:76-79.
	// 3. En cada lista van los nodos antes que los enlaces : motor/src/colmena/liquido/rejilla.rs:226-231 y 290-298.

	static_assert(offsetof(LiquidoGpu , anillo) == offsetof(LiquidoGpu , indices) + sizeof(LiquidoGpu :: indices) , "anillo debe seguir a indices en LiquidoGpu") ;

	static_assert(offsetof(LiquidoGpu , anillo) + sizeof(LiquidoGpu :: anillo) == sizeof(LiquidoGpu) , "anillo debe ser el último campo de LiquidoGpu") ;

	std :: size_t bytes = sizeof(liquido_) ;

	const bool mismo_anillo = anillo_subido_ && std :: memcmp(&liquido_.anillo , &ultimo_anillo_ , sizeof(ultimo_anillo_)) == 0 ;

	if (mismo_anillo) {

		const auto cols = static_cast<std :: uint32_t>(liquido_.rejilla[3]) ;

		const auto filas = static_cast<std :: uint32_t>(liquido_.cuenta[3]) ;

		const std :: uint64_t total_celdas = static_cast<std :: uint64_t>(cols) * static_cast<std :: uint64_t>(filas) ;

		const std :: uint64_t max_celdas = static_cast<std :: uint64_t>(liquido_.celdas.size()) * 4u ;

		if (cols > 0 && filas > 0 && total_celdas <= max_celdas) {

			const auto ultima = static_cast<std :: size_t>(total_celdas - 1u) ;

			const std :: uint32_t w = liquido_.celdas[ultima >> 2][ultima & 3u] ;

			const std :: uint32_t usados = (w & 0xFFFFu) + (w >> 16) ;

			const std :: size_t grupos = std :: min<std :: size_t>((usados + 7u) >> 3 , liquido_.indices.size()) ;

			bytes = offsetof(LiquidoGpu , indices) + grupos * sizeof(liquido_.indices[0]) ;

		}

	} else {

		ultimo_anillo_ = liquido_.anillo ;

		anillo_subido_ = true ;

	}

	ctx->UpdateBuffer(pipes_->uniforme , 0 , bytes , &liquido_ , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

	// el cbuffer de los racimos, si cambió : «Racimos» es MUTABLE y Diligent ignora un segundo Set
	// sobre la misma SRB, así que si ya había uno atado se crea una SRB nueva (con los estáticos)

	IBuffer * racimos = racimos_.uniforme() ;

	if (racimos != atado_) {

		if (atado_) {

			pipes_->binding.Release() ;

			pipes_->pipeline->CreateShaderResourceBinding(&pipes_->binding , true) ;

		}

		if (racimos && pipes_->binding) {

			if (auto * v = pipes_->binding->GetVariableByName(SHADER_TYPE_PIXEL , "Racimos")) { v->Set(racimos) ; }

			atado_ = racimos ;

		} else {

			atado_ = nullptr ;

		}

	}

}

void PasadaLiquido :: dibujar(IDeviceContext * ctx , const Fotograma &) {

	if (!hay_ || !atado_) { return ; }

	ctx->SetPipelineState(pipes_->pipeline) ;

	ctx->CommitShaderResources(pipes_->binding , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

	DrawAttribs draw ;

	draw.NumVertices = 6 ;

	ctx->Draw(draw) ;

}

}  // namespace shd :: colmena
