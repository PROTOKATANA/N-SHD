# include "pasada_liquido.h"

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
// el de la pasada de los racimos (RacimosGpu) : sus celdas, deformadas con su gelatina
cbuffer Racimos {
  float4 r_forma;         // alto de una celda, su ancho, el radio de sus esquinas, la apotema pegada
  float4 r_cuenta;        // celdas, racimos, 0, 0
  float4 r_colores[128];
  uint4 r_racimos[128];   // la primera celda de cada racimo y cuántas
  float4 r_celdas[512];   // cada celda : su centro (x, y, mundo), su racimo, 0
  float4 r_lineales[512]; // cada celda : su deformación lineal, por filas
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

// La distancia a un hexágono deformado (convexo, sus seis vértices en orden), negativa dentro :
// la del lado más cercano; dentro, si queda a la izquierda de todos
float hexagono_deformado(float2 p, float2 v[6]) {
  float d = 1e18;
  bool dentro = true;
  [unroll] for (uint k = 0u; k < 6u; ++k) {
    float2 a = v[k];
    float2 e = v[(k + 1u) % 6u] - a;
    float2 w = p - a;
    float2 b = w - e * saturate(dot(w, e) / max(dot(e, e), 1e-12));
    d = min(d, dot(b, b));
    dentro = dentro && (e.x * w.y - e.y * w.x) >= 0.0;
  }
  return dentro ? -sqrt(d) : sqrt(d);
}

// La burbuja de un nodo, negativa dentro. La de un racimo (colores.a, su radio) son sus celdas
// pegadas a sus vecinas, deformadas con su gelatina, crecidas lo que asoma su anillo (Katana,
// 2026-12-06) : su distancia exacta, sin rejillas, sin partículas y sin bultos. Las celdas se unen
// con la smin cúbica, de una apotema : rellena las muescas entre las puntas de las del borde, y la
// burbuja va en curva de una a otra, sin esquinas. Solo abulta en esas muescas, y menos que la
// holgura de la burbuja (HOLGURA_BURBUJA, en la red). Una celda que queda más lejos que la más cercana
// más la fusión no cambia nada : se salta
float gota_nodo(float2 p, uint e) {
  float r = colores[e].a;
  if (r > 0.0) {
    uint4 rac = r_racimos[e];
    float apotema = r_forma.w;
    float k = apotema;
    // lo más lejos que llega un vértice de una celda desde su centro, con la deformación acotada
    // (determinante de 0,3 a 3) : su punta por la mayor escala de la celda
    float punta = apotema * 1.1547005;
    float d = 1e9;
    for (uint c = rac.x; c < rac.x + rac.y; ++c) {
      float2 centro = r_celdas[c].xy;
      float4 l = r_lineales[c];
      float escala = sqrt(dot(l, l));
      if (length(p - centro) - punta * escala > d + k) continue;
      float2 v[6];
      [unroll] for (uint j = 0u; j < 6u; ++j) {
        float ang = radians(30.0 + 60.0 * float(j));
        float2 q = punta * float2(cos(ang), sin(ang));
        v[j] = centro + float2(dot(l.xy, q), dot(l.zw, q));
      }
      float h;
      d = smin3(hexagono_deformado(p, v), d, k, h);
    }
    return d - anillo.x * r;
  }
  // el ancla de un puente, en medio de varios racimos de una pieza : no es una gota, su cuello se
  // funde con la burbuja de su pieza
  if (r < 0.0) return 1e9;
  return length(p - nodos[e].xy) - forma.x * nodos[e].z;
}

// Las piezas distintas que un píxel funde a la vez : en una celda de la rejilla caben de sobra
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
  float dn = 1e9;
  float de = 1e9;
  float3 coln = float3(0.0, 0.0, 0.0);
  float3 cole = float3(0.0, 0.0, 0.0);
  float dt = 1e9;
  float3 colt = float3(0.0, 0.0, 0.0);
  float h;
  // las piezas del píxel : su número, su burbuja y su color. Las que no quepan, sueltas en dn
  float pieza_d[PIEZAS] = { 1e9, 1e9, 1e9, 1e9 };
  float3 pieza_c[PIEZAS] = { float3(0.0, 0.0, 0.0), float3(0.0, 0.0, 0.0), float3(0.0, 0.0, 0.0), float3(0.0, 0.0, 0.0) };
  uint pieza_n[PIEZAS] = { 0xFFFFFFFFu, 0xFFFFFFFFu, 0xFFFFFFFFu, 0xFFFFFFFFu };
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
  for (uint k = inicio; k < fin; ++k) {
    uint doble = indices[k >> 3][(k >> 1) & 3u];
    uint e = (k & 1u) != 0u ? (doble >> 16) : (doble & 0xFFFFu);
    if (e < nn) {
      // la gota, en el campo de su pieza, fundida con las demás de la pieza como en nodos : la
      // fusión, en radios de la gota que llega
      float g = gota_nodo(p, e);
      uint n = uint(nodos[e].w);
      // los bucles, de tamaño fijo y desenrollados : con un índice que varía, las listas salían de
      // los registros a la memoria local, y el líquido tardaba 0,47 ms en vez de 0,31 (GTX 1070, 1920 × 1080)
      bool nueva = true;
      [unroll] for (uint j = 0u; j < PIEZAS; ++j) {
        if (j < piezas && pieza_n[j] == n) {
          pieza_d[j] = smin(g, pieza_d[j], forma.z * nodos[e].z, h);
          pieza_c[j] = lerp(pieza_c[j], colores[e].rgb, h);
          nueva = false;
        }
      }
      if (nueva && piezas < PIEZAS) {
        [unroll] for (uint j = 0u; j < PIEZAS; ++j) {
          if (j == piezas) { pieza_n[j] = n; pieza_d[j] = g; pieza_c[j] = colores[e].rgb; }
        }
        ++piezas;
      } else if (nueva && g < dn) { dn = g; coln = colores[e].rgb; }
    } else {
      uint q = e - nn;
      uint4 par = aristas[q >> 1];
      uint a = (q & 1u) != 0u ? par.z : par.x;
      uint b = (q & 1u) != 0u ? par.w : par.y;
      float2 pa = nodos[a].xy;
      float2 ab = nodos[b].xy - pa;
      float t = saturate(dot(p - pa, ab) / max(dot(ab, ab), 1e-6));
      // el tubo del enlace, del grosor de los de nodos, con su color, el del tramo; unido a los
      // demás tubos con un redondeo de su radio : engorda a lo sumo un cuarto de él donde se tocan
      float tubo = length(p - pa - ab * t) - forma.y * anillo.y;
      float3 colc = lerp(colores[a].rgb, colores[b].rgb, t);
      dt = smin(tubo, dt, forma.y * anillo.y, h);
      colt = lerp(colt, colc, h);
      // y el cuello, el tubo fundido con la burbuja de la pieza de cada extremo (una vez si los
      // dos son de la misma), tan grande como la gota del extremo, como en nodos; al fundirse, su
      // color pasa al de la burbuja
      float c = tubo;
      [unroll] for (uint lado = 0u; lado < 2u; ++lado) {
        uint x = lado == 0u ? a : b;
        uint n = uint(nodos[x].w);
        if (lado == 1u && n == uint(nodos[a].w)) continue;
        bool hay = false;
        float g = 1e9;
        float3 gc = colores[x].rgb;
        [unroll] for (uint j = 0u; j < PIEZAS; ++j) {
          if (j < piezas && pieza_n[j] == n) { g = pieza_d[j]; gc = pieza_c[j]; hay = true; }
        }
        // si su pieza no está en la celda, la gota sola : leer su distancia cuesta, solo entonces
        if (!hay) g = gota_nodo(p, x);
        c = smin3(g, c, forma.z * nodos[x].z, h);
        colc = lerp(colc, gc, h);
      }
      if (c < de) { de = c; cole = colc; }
    }
  }
  [unroll] for (uint j = 0u; j < PIEZAS; ++j) { if (j < piezas && pieza_d[j] < dn) { dn = pieza_d[j]; coln = pieza_c[j]; } }
  float d = min(dn, min(de, dt));
  float3 col = dn <= min(de, dt) ? coln : (de <= dt ? cole : colt);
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

		// los racimos se atan después : su cbuffer lo crea su pasada, al preparar, tras esta

		const ShaderResourceVariableDesc fijas[] = {

			{ SHADER_TYPE_VERTEX | SHADER_TYPE_PIXEL , "Camara" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC } ,

			{ SHADER_TYPE_PIXEL , "Liquido" , SHADER_RESOURCE_VARIABLE_TYPE_STATIC }

		} ;

		pso.PSODesc.ResourceLayout.DefaultVariableType = SHADER_RESOURCE_VARIABLE_TYPE_DYNAMIC ;

		pso.PSODesc.ResourceLayout.Variables = fijas ;

		pso.PSODesc.ResourceLayout.NumVariables = 2 ;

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

	}

	const rust :: Slice<const Nodo> nodos(f.nodos->data() , f.nodos->size()) ;

	const rust :: Slice<const std :: uint32_t> aristas(f.aristas->data() , f.aristas->size()) ;

	const rust :: Slice<const std :: uint32_t> piezas = f.piezas ? rust :: Slice<const std :: uint32_t>(f.piezas->data() , f.piezas->size()) : rust :: Slice<const std :: uint32_t>() ;

	hay_ = f.escena.cuenta_nodos && rellenar_liquido(f.escena , nodos , aristas , piezas , liquido_ , camara , con_rejilla_) ;

	return true ;

}

void PasadaLiquido :: subir(IDeviceContext * ctx , const Fotograma &) {

	if (!hay_) { return ; }

	ctx->UpdateBuffer(pipes_->uniforme , 0 , sizeof(liquido_) , &liquido_ , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

	// el cbuffer de los racimos, si cambió (su pasada rehace sus pipelines con el dispositivo)

	IBuffer * racimos = racimos_.uniforme() ;

	if (racimos != atado_) {

		if (auto * v = pipes_->binding->GetVariableByName(SHADER_TYPE_PIXEL , "Racimos")) { v->Set(racimos) ; }

		atado_ = racimos ;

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
