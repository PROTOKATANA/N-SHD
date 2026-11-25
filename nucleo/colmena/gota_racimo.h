# pragma once

# include <string>

# include "Buffer.h"

# include "DeviceContext.h"

# include "PipelineState.h"

# include "RefCntAutoPtr.hpp"

# include "ShaderResourceBinding.h"

# include "gpu.h"

namespace shd :: colmena {

// Los hexágonos del racimo de una gota, deformados con ella : cada celda, un abanico de doce
// triángulos alrededor de su centro, y cada vértice, en su sitio de reposo más lo que se ha movido
// ese sitio (DeformacionGota). El borde redondeado y el suavizado se calculan en las coordenadas de
// reposo de la celda : en reposo, con desplazamiento cero, son los hexágonos sólidos de PasadaRacimos

class PinturaRacimo {

public:

	// `camara` y `uniforme`, los cbuffers «Camara» y «Gota»; `desplazamiento`, el de DeformacionGota

	bool crear(const Gpu & gpu , Diligent :: IBuffer * camara , Diligent :: IBuffer * uniforme , const std :: string & hlsl , Diligent :: IBuffer * desplazamiento , std :: string & error) ;

	// Con el objetivo fijado : `celdas` hexágonos

	void dibujar(Diligent :: IDeviceContext * ctx , Diligent :: Uint32 celdas) ;

private:

	Diligent :: RefCntAutoPtr<Diligent :: IPipelineState> pipeline_ ;

	Diligent :: RefCntAutoPtr<Diligent :: IShaderResourceBinding> binding_ ;

} ;

}  // namespace shd :: colmena
