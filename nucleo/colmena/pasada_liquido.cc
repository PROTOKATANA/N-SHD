# include "pasada_liquido.h"

# include <string>

# include <utility>

# include <vector>

# include "PipelineState.h"

# include "RefCntAutoPtr.hpp"

# include "Shader.h"

# include "ShaderResourceBinding.h"

# include "computo.h"

# include "gota_comun.h"

# include "gpu.h"

# include "numero_hlsl.h"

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
  float4 colores[256];    // rgb, y en a el radio (mundo) de la rejilla de su gota; 0, sin gota
  uint4 aristas[256];     // dos enlaces por elemento: (a0, b0, a1, b1)
  uint4 celdas[256];      // por celda: inicio (16 bits bajos) y cuántos (16 altos)
  uint4 indices[3068];    // dos elementos de 16 bits por uint: nodo i, o enlace nodos + e
  float4 anillo;          // lo que asoma el anillo alrededor de cada gota (radios), 0, 0, 0
};
struct Entrada { float4 Position : SV_POSITION; float2 Mundo : TEXCOORD0; };

// Unión suave polinómica; h es el peso de a (sirve también para el color).
// Se escribe como min(a, b) menos el redondeo, no como lerp(b, a, h) - ...:
// con b = 1e9 (el campo vacío) el lerp resta números grandes y en float32
// redondea la distancia a múltiplos de 64 (un disco de borde duro).
float smin(float a, float b, float k, out float h) {
  h = saturate(0.5 + 0.5 * (b - a) / k);
  float m = max(k - abs(a - b), 0.0) / k;
  return min(a, b) - m * m * k * 0.25;
}

// La gota de un nodo, negativa dentro. Cada gota (colores.a, el radio de su rejilla) es un
// anillo alrededor de ella, a lo que asoma : no un círculo, sino la gota con su forma,
// aplastada contra un borde o contra otra gota. Como el vórtice de nodos. Lo lejos que queda
// cada una, en lejos_de_la_gota, delante (distancias_hlsl)
float gota_nodo(float2 p, uint e) {
  float r = colores[e].a;
  if (r > 0.0) return (lejos_de_la_gota(e, (p - nodos[e].xy) / r) - anillo.x) * r;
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
        c = smin(g, c, forma.z * nodos[x].z, h);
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

// Lo lejos que queda cada gota (DistanciaGota) : en radios, en su rejilla de M × M celdas de ± VISTA
// radios alrededor de su nodo, entre las cuatro celdas de alrededor; fuera, lo del borde más lo que queda.
// Un buffer por gota, distancia_0 para la del nodo 0 y así hasta MAX_GOTAS : se atan sin copiar, y
// el pintado lee lo que la gota dejó en el mismo fotograma, como en nodos

std :: string distancias_hlsl() {

	std :: string s ;

	for (Uint32 k = 0 ; k < max_gotas() ; k++) {

		const std :: string b = "distancia_" + std :: to_string(k) ;

		s += "StructuredBuffer<float> " + b + ";\n" ;

		s += "float lejos_" + std :: to_string(k) + "(int i, float2 f) { return lerp(lerp(" + b + "[i], " + b + "[i + 1], f.x), lerp(" + b + "[i + int(M)], " + b + "[i + int(M) + 1], f.x), f.y); }\n" ;

	}

	s += "float lejos_de_la_gota(uint e, float2 q) {\n" ;

	s += "  float2 g = (q + VISTA) / (2.0 * VISTA / float(M)) - 0.5;\n" ;

	// fuera de la rejilla, lo del borde más lo que queda hasta él : continuo, sin el salto a lejos que
	// cortaba en recto el cuello que aún se fundía con la gota

	s += "  float2 borde = clamp(g, 0.0, float(M) - 1.001);\n  float fuera = length(g - borde) * (2.0 * VISTA / float(M));\n" ;

	s += "  int2 a = int2(floor(borde));\n  float2 f = borde - float2(a);\n  int i = a.y * int(M) + a.x;\n  switch (e) {\n" ;

	for (Uint32 k = 0 ; k < max_gotas() ; k++) { s += "    case " + std :: to_string(k) + "u: return lejos_" + std :: to_string(k) + "(i, f) + fuera;\n" ; }

	s += "  }\n  return 1e3;\n}\n" ;

	return s ;

}

}  // namespace

// Pipeline y cbuffer del líquido, en un dispositivo

struct PasadaLiquido :: Pipelines {

	IRenderDevice * device = nullptr ;

	RefCntAutoPtr<IPipelineState> pipeline ;

	RefCntAutoPtr<IShaderResourceBinding> binding ;

	RefCntAutoPtr<IBuffer> uniforme ;

	// mientras una gota no existe en el dispositivo (o su nodo no está), esta ocupa su sitio :
	// lejos en toda la rejilla, sin anillo

	RefCntAutoPtr<IBuffer> lejana ;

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

		// la rejilla de la distancia de cada gota : la de lo cerca (CercaGota)
		const std :: string ps_fuente = "#define M " + std :: to_string(lado_canal) + "u\n#define VISTA " + numero_hlsl(desc_gota().vista) + "\n" + distancias_hlsl() + liquido_ps ;

		shader.Source = ps_fuente.c_str() ;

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

		BufferDesc d_lejana ;

		d_lejana.Name = "Colmena liquido sin gota" ;

		d_lejana.Usage = USAGE_IMMUTABLE ;

		d_lejana.BindFlags = BIND_SHADER_RESOURCE ;

		d_lejana.Mode = BUFFER_MODE_STRUCTURED ;

		d_lejana.ElementByteStride = sizeof(float) ;

		d_lejana.Size = static_cast<Uint64>(lado_canal) * lado_canal * sizeof(float) ;

		d_lejana.ImmediateContextMask = gpu.mascara ;

		const std :: vector<float> lejos(static_cast<std :: size_t>(lado_canal) * lado_canal , 1e3f) ;

		BufferData datos(lejos.data() , d_lejana.Size) ;

		gpu.device->CreateBuffer(d_lejana , &datos , &lejana) ;

		if (!lejana) { return gpu_fallo(error , "No se pudo crear la distancia lejana del liquido") ; }

		GraphicsPipelineStateCreateInfo pso = gpu_pso_mezcla("Colmena liquido") ;

		// la distancia de la gota se ata después (cambia si la gota se rehace)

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

PasadaLiquido :: PasadaLiquido(std :: vector<const DistanciaGota *> gotas , bool con_rejilla) : gotas_(std :: move(gotas)) , con_rejilla_(con_rejilla) {

	if (gotas_.size() > max_gotas()) { gotas_.resize(max_gotas()) ; }

	atadas_.assign(max_gotas() , nullptr) ;

}

PasadaLiquido :: ~PasadaLiquido() = default ;

bool PasadaLiquido :: preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & camara , std :: string & error) {

	if (!pipes_ || pipes_->device != gpu.device) {

		auto nuevos = std :: make_unique<Pipelines>() ;

		if (!nuevos->crear(gpu , f.uniforme_camara , error)) { return false ; }

		pipes_ = std :: move(nuevos) ;

		atadas_.assign(max_gotas() , nullptr) ;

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

	// la distancia de cada gota, si cambió (las gotas se crean al preparar, después que esta); la
	// lejana, mientras no exista

	for (std :: size_t k = 0 ; k < atadas_.size() ; k++) {

		IBuffer * distancia = k < gotas_.size() && gotas_[k] ? gotas_[k]->distancia_gota() : nullptr ;

		if (!distancia) { distancia = pipes_->lejana ; }

		if (distancia == atadas_[k]) { continue ; }

		const std :: string nombre = "distancia_" + std :: to_string(k) ;

		if (auto * v = pipes_->binding->GetVariableByName(SHADER_TYPE_PIXEL , nombre.c_str())) { v->Set(gpu_lectura(distancia)) ; }

		atadas_[k] = distancia ;

	}

}

void PasadaLiquido :: dibujar(IDeviceContext * ctx , const Fotograma &) {

	if (!hay_) { return ; }

	ctx->SetPipelineState(pipes_->pipeline) ;

	ctx->CommitShaderResources(pipes_->binding , RESOURCE_STATE_TRANSITION_MODE_TRANSITION) ;

	DrawAttribs draw ;

	draw.NumVertices = 6 ;

	ctx->Draw(draw) ;

}

}  // namespace shd :: colmena
