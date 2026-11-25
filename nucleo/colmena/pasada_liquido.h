# pragma once

# include <memory>

# include <string>

# include <vector>

# include "distancia_gota.h"

# include "pasada.h"

namespace shd :: colmena {

// Los enlaces como un líquido (una gota alrededor de cada nodo, unida a sus
// vecinos por cuellos que se estrechan en el medio). Es un campo de distancia :
// unión suave (smin polinómica) de una gota por nodo y una cápsula fina por
// enlace, evaluado en un quad que cubre la caja del grafo. El color se mezcla
// con el mismo factor de la smin : cada cuello pasa del color de un nodo al del
// otro. En la colmena cada nodo es una gota, y su gota en el líquido es un anillo
// que la sigue, como la del vórtice de nodos

class PasadaLiquido : public Pasada {

public:

	// `gotas`, la de cada nodo, en su orden (la del nodo 0 primero), hasta max_gotas : la gota
	// de cada nodo es un anillo alrededor de ella, que sigue su forma. No son suyas : quien las
	// crea las mantiene vivas mientras viva esta. `con_rejilla` en false : la lista completa en
	// cada píxel, para comparar lo que se pinta con y sin rejilla

	explicit PasadaLiquido(std :: vector<const DistanciaGota *> gotas , bool con_rejilla = true) ;

	~PasadaLiquido() override ;

	bool preparar(const Gpu & gpu , const Fotograma & f , CamaraGpu & camara , std :: string & error) override ;

	void subir(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	void dibujar(Diligent :: IDeviceContext * ctx , const Fotograma & f) override ;

	const char * nombre() const override { return "liquido" ; }

private:

	struct Pipelines ;

	std :: unique_ptr<Pipelines> pipes_ ;

	LiquidoGpu liquido_{} ;

	std :: vector<const DistanciaGota *> gotas_ ;

	bool con_rejilla_ ;

	// la distancia que tiene atada el pintado de cada gota : cambia si la gota se rehace

	std :: vector<Diligent :: IBuffer *> atadas_ ;

	bool hay_ = false ;

} ;

}  // namespace shd :: colmena
