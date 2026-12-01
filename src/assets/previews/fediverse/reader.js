const articles = [...document.querySelectorAll('.story')];
const filters = [...document.querySelectorAll('[data-filter]')];
const people = [...document.querySelectorAll('[data-person]')];
const search = document.querySelector('.search input');
const selection = document.querySelector('.selection');
let filter = 'Nieuwste';
let author = '';

function render() {
  const query = search.value.trim().toLocaleLowerCase('nl');
  let count = 0;
  for (const article of articles) {
    const matchesFilter = filter === 'Nieuwste' || article.dataset.day === filter ||
      article.dataset.type === filter ||
      (filter === 'Mijn likes' && article.querySelector('.like').getAttribute('aria-pressed') === 'true');
    const matchesAuthor = !author || article.dataset.author === author;
    const matchesText = article.textContent.toLocaleLowerCase('nl').includes(query);
    article.hidden = !(matchesFilter && matchesAuthor && matchesText);
    if (article.hidden) article.querySelectorAll('audio,video').forEach(player => player.pause());
    else count++;
  }
  for (const button of filters) button.setAttribute('aria-pressed', button.dataset.filter === filter);
  for (const button of people) button.setAttribute('aria-pressed', button.dataset.person === author);
  const currentPerson = people.find(button => button.dataset.person === author);
  const message = count + (count === 1 ? ' bericht' : ' berichten') +
    (currentPerson ? ' van ' + currentPerson.querySelector('b').textContent : '');
  selection.hidden = filter === 'Nieuwste' && !query && !author;
  selection.querySelector('span').textContent = message;
  document.querySelector('#results').textContent = message;
  document.querySelector('#empty').hidden = count !== 0;
}

for (const button of filters) button.addEventListener('click', () => {
  filter = button.dataset.filter;
  render();
});
for (const button of people) button.addEventListener('click', () => {
  author = author === button.dataset.person ? '' : button.dataset.person;
  render();
  if (matchMedia('(max-width: 899px)').matches) document.querySelector('#krant').scrollIntoView();
});
for (const button of document.querySelectorAll('.like')) button.addEventListener('click', () => {
  button.setAttribute('aria-pressed', button.getAttribute('aria-pressed') !== 'true');
  render();
  if (button.closest('.story').hidden) filters.find(b => b.dataset.filter === filter).focus();
});
search.addEventListener('input', render);
document.querySelector('#reset').addEventListener('click', () => {
  filter = 'Nieuwste';
  author = '';
  search.value = '';
  render();
  search.focus();
});
for (const conversation of document.querySelectorAll('.conversation')) {
  conversation.addEventListener('toggle', () => {
    const unread = conversation.querySelector('.unread');
    if (!conversation.open || !unread) return;
    unread.remove();
    const count = document.querySelectorAll('.conversation .unread').length;
    document.querySelector('.unread-count').textContent = count + ' ongelezen';
  });
}
