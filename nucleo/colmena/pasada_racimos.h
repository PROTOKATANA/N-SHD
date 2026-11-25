# pragma once

# include <memory>

# include <string>

# include "pasada.h"

namespace shd :: colmena {

// Los racimos de hexágonos : las celdas de cada nodo, con la punta arriba y las esquinas
// redondeadas, del color de su nodo, como en la colmena de pestañas de CORTEX. Van encima de
// todo, en lugar de la gota, que no se pinta. Rígidos : aún no siguen a su gota cuando se aplasta

class PasadaRacimos : public Pasada {

public:

	PasadaRacimos() ;

	~PasadaRacimos() override ;

	bool preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & camara , std :: string & error) override ;

	void subir(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	void dibujar(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	const char * nombre() const override { return "racimos" ; }

private:

	struct Pipelines ;

	std :: unique_ptr<Pipelines> pipes_ ;

	rust :: Box<EstadoRacimos> estado_ ;

	RacimosGpu racimos_{} ;

	bool hay_ = false ;

} ;

}  // namespace shd :: colmena
