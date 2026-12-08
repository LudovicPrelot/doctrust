<?php

// Cas « événements de cycle de vie » du profil Caracal : écouteurs prePersist,
// preUpdate et postFlush, et usage interne UnitOfWork::recomputeSingleEntityChangeSet
// pour reporter dans le changeset un champ modifié pendant preUpdate
// (motif de BlameableListener). Constat sur ORM 3.8 : UnitOfWork recalcule déjà
// le changeset après preUpdate (src/UnitOfWork.php, executeUpdates) ; l'appel
// explicite est redondant mais doit rester accepté sans double écriture.

declare(strict_types=1);

namespace Doctrust\Compat\Cases\LifecycleEvents;

use Doctrine\Common\EventManager;
use Doctrine\ORM\Event\PostFlushEventArgs;
use Doctrine\ORM\Event\PrePersistEventArgs;
use Doctrine\ORM\Event\PreUpdateEventArgs;
use Doctrine\ORM\Events;
use Doctrine\ORM\Mapping as ORM;

require __DIR__ . '/bootstrap.php';

#[ORM\Entity]
#[ORM\Table(name: 'case_note')]
class Note
{
    #[ORM\Id, ORM\GeneratedValue, ORM\Column]
    public ?int $id = null;

    #[ORM\Column(nullable: true)]
    public ?string $updatedBy = null;

    public function __construct(#[ORM\Column] public string $title)
    {
    }
}

final class Listener
{
    /** @var list<string> */
    public array $seen = [];

    public function __construct(private readonly bool $recompute)
    {
    }

    public function prePersist(PrePersistEventArgs $args): void
    {
        $this->seen[] = Events::prePersist;
        $args->getObject()->updatedBy = 'persist';
    }

    public function preUpdate(PreUpdateEventArgs $args): void
    {
        $this->seen[] = Events::preUpdate;
        $entity = $args->getObject();
        $entity->updatedBy = 'update';
        if ($this->recompute) {
            $manager = $args->getObjectManager();
            $manager->getUnitOfWork()->recomputeSingleEntityChangeSet($manager->getClassMetadata($entity::class), $entity);
        }
    }

    public function postFlush(PostFlushEventArgs $args): void
    {
        $this->seen[] = Events::postFlush;
    }
}

/** @return array{seen: list<string>, stored: mixed} */
function run(bool $recompute): array
{
    $listener = new Listener($recompute);
    $events = new EventManager();
    $events->addEventListener([Events::prePersist, Events::preUpdate, Events::postFlush], $listener);
    $manager = \caseEntityManager([Note::class], events: $events);

    $note = new Note('synthétique');
    $manager->persist($note);
    $manager->flush();
    $afterInsert = $listener->seen;
    $listener->seen = [];
    $note->title = 'modifiée';
    $manager->flush();

    return [
        'insert' => $afterInsert,
        'update' => $listener->seen,
        'stored' => $manager->getConnection()->fetchOne('SELECT updated_by FROM case_note WHERE id = ?', [$note->id]),
    ];
}

$with = run(true);
$without = run(false);

\report('orm.lifecycle-events', [
    \check('insertion : prePersist puis postFlush', $with['insert'] === [Events::prePersist, Events::postFlush], $with['insert']),
    \check('mise à jour : preUpdate puis postFlush', $with['update'] === [Events::preUpdate, Events::postFlush], $with['update']),
    \check('avec recomputeSingleEntityChangeSet, le champ modifié en preUpdate est écrit', $with['stored'] === 'update', $with['stored']),
    \check('sans appel explicite, ORM recalcule lui-même après preUpdate : même valeur écrite', $without['stored'] === 'update', $without['stored']),
    \check('l\'appel explicite ne change pas les événements observés', $with['update'] === $without['update'], $without['update']),
]);
