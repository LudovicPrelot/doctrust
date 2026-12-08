<?php

// Cas « carte d'identité » du profil Caracal : usage interne
// UnitOfWork::getIdentityMap() pour lire les entités gérées sans requête
// (motif de GalleryManager::siblingsInMemory).

declare(strict_types=1);

namespace Doctrust\Compat\Cases\IdentityMap;

use Doctrine\ORM\Mapping as ORM;

require __DIR__ . '/bootstrap.php';

#[ORM\Entity, ORM\Table(name: 'case_photo')]
class Photo
{
    #[ORM\Id, ORM\GeneratedValue, ORM\Column]
    public ?int $id = null;

    public function __construct(#[ORM\Column] public string $label)
    {
    }
}

$manager = \caseEntityManager([Photo::class]);
$first = new Photo('photo-1');
$second = new Photo('photo-2');
$manager->persist($first);
$manager->persist($second);
$manager->flush();

$map = $manager->getUnitOfWork()->getIdentityMap()[Photo::class] ?? [];
$keys = array_map('intval', array_keys($map));
sort($keys);
$sameInstance = $manager->find(Photo::class, $first->id) === $first && ($map[$first->id] ?? null) === $first;
$manager->clear();
$afterClear = $manager->getUnitOfWork()->getIdentityMap()[Photo::class] ?? [];

\report('orm.identity-map', [
    \check('après flush, la carte indexe les entités gérées par identifiant', $keys === [$first->id, $second->id], $keys),
    \check('la carte et find() rendent la même instance', $sameInstance),
    \check('clear() vide la carte', $afterClear === [], count($afterClear)),
]);
