# pragma once

# include <cstddef>

# include <string>

# include <vector>

# include "Buffer.h"

# include "DeviceContext.h"

# include "RefCntAutoPtr.hpp"

# include "ShaderResourceBinding.h"

# include "computo.h"

# include "gota_particulas.h"

# include "gpu.h"

# include "medidor.h"

namespace shd :: colmena {

// Cuánto se aparta la gota de su forma de reposo, en cada sitio de su racimo : cada partícula deja lo
// que va de su sitio (su hogar, donde se sembró) a donde está, en la celda de su sitio. Es un campo
// de los sitios de reposo, no de donde están las partículas : con él, un punto del racimo en reposo
// sabe adónde ha ido, y los hexágonos se dibujan deformados con la gota (PinturaRacimo). En reposo
// vale cero, y los hexágonos son los sólidos

// Lado de su rejilla, sobre los ± VISTA radios de la gota : celdas de 0,0625 radios, con unas cinco
// partículas cada una

constexpr Diligent :: Uint32 lado_deformacion = 96 ;

class DeformacionGota {

public:

	bool crear(const Gpu & gpu , Diligent :: IBuffer * uniforme , const std :: string & hlsl , const ParticulasGota :: Lecturas & particulas , std :: string & error) ;

	// Con el estado `actual` de las partículas. Mide en `banco`, en `primera`

	void avanzar(Diligent :: IDeviceContext * ctx , int actual , Medidor * banco , std :: size_t primera) ;

	// Por celda, tres int : el desplazamiento (x, y) en radios y el peso, en coma fija y sumados

	Diligent :: IBuffer * desplazamiento() const { return desp_ ; }

	static std :: vector<std :: string> tramos() { return { "gota deformacion" } ; }

private:

	Gpu gpu_ ;

	Diligent :: RefCntAutoPtr<Diligent :: IBuffer> desp_ ;

	Kernel limpiar_ , salpicar_ ;

	Diligent :: RefCntAutoPtr<Diligent :: IShaderResourceBinding> limpiar_b_ , salpicar_b_[2] ;

} ;

// Lo que leen los shaders del campo : `desplazamiento_en(r)`, lo que se ha movido el sitio de
// reposo `r` (radios), entre las cuatro celdas de alrededor que tienen partículas. Va detrás de
// hlsl_gota (gota_comun.h), con el buffer `desp`

std :: string hlsl_deformacion() ;

}  // namespace shd :: colmena
