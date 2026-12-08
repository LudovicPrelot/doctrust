<?php

// Cas « filtre SQL » du profil Caracal : SQLFilter déclaré inactif, activé et
// paramétré à la demande, qui lit les attributs de l'entité par
// ClassMetadata::getReflectionClass() (motif de StructureFilter).

declare(strict_types=1);

namespace Doctrust\Compat\Cases\SqlFilter;

use Attribute;
use Doctrine\ORM\Configuration;
use Doctrine\ORM\EntityManagerInterface;
use Doctrine\ORM\Mapping as ORM;
use Doctrine\ORM\Mapping\ClassMetadata;
use Doctrine\ORM\Query\Filter\SQLFilter;

require __DIR__ . '/bootstrap.php';

#[Attribute(Attribute::TARGET_CLASS)]
final class Scoped
{
}

#[ORM\Entity, ORM\Table(name: 'case_scoped'), Scoped]
class Record
{
    #[ORM\Id, ORM\GeneratedValue, ORM\Column]
    public ?int $id = null;

    public function __construct(#[ORM\Column] public int $structureId)
    {
    }
}

#[ORM\Entity, ORM\Table(name: 'case_plain')]
class Plain
{
    #[ORM\Id, ORM\GeneratedValue, ORM\Column]
    public ?int $id = null;
}

final class StructureFilter extends SQLFilter
{
    public function addFilterConstraint(ClassMetadata $targetEntity, string $targetTableAlias): string
    {
        if ($targetEntity->getReflectionClass()->getAttributes(Scoped::class) === []) {
            return '';
        }

        return sprintf('%s.structure_id = %s', $targetTableAlias, $this->getParameter('structure_id'));
    }
}

$manager = \caseEntityManager(
    [Record::class, Plain::class],
    static fn (Configuration $config) => $config->addFilter('structure', StructureFilter::class),
);
foreach ([1, 1, 2] as $structure) {
    $manager->persist(new Record($structure));
}
$manager->persist(new Plain());
$manager->persist(new Plain());
$manager->flush();
$manager->clear();

$count = static fn (EntityManagerInterface $m, string $class): int =>
    count($m->createQuery("SELECT e FROM $class e")->getResult());

$filters = $manager->getFilters();
$initial = [$filters->isEnabled('structure'), $count($manager, Record::class)];
$filters->enable('structure')->setParameter('structure_id', 1);
$enabled = [$count($manager, Record::class), $count($manager, Plain::class)];
$filters->disable('structure');
$disabled = $count($manager, Record::class);

\report('orm.sql-filter', [
    \check('déclaré, le filtre est inactif et ne restreint rien', $initial === [false, 3], $initial),
    \check('activé et paramétré, il restreint l\'entité marquée et laisse les autres', $enabled === [2, 2], $enabled),
    \check('désactivé, toutes les lignes reviennent', $disabled === 3, $disabled),
]);
